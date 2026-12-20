"""Build dystrybucji: tokeny, SOUL z protokołem, roster, rubryki sędziego, trasy Telegrama, układ kontenera i natywny.

Budowa skilli zewnętrznych i crona wymaga drzewa Hermesa: pełny test uruchamia się tylko przy
JARVO_TEST_HERMES_SRC=/ścieżka/do/hermes-agent (opcjonalnie JARVO_HERMES_PYTHON z zależnościami Hermesa).
Układ natywny (docs/NATYWNIE.md S06) budujemy dla Windows na każdym systemie (ścieżki jako PureWindowsPath).
"""

from __future__ import annotations

import dataclasses
import fnmatch
import json
import os
import re
import shlex
import shutil
from pathlib import Path, PureWindowsPath

import pytest

import build
import fleetlib as fl

EMPTY_LOCK = {"sources": {}, "agents": {}}
ENV = {"TELEGRAM_OWNER_ID": "111111111", "TELEGRAM_HQ_CHAT_ID": "-1002222222222",
       "TELEGRAM_TOPIC_SHERLOCK": "11", "TELEGRAM_TOPIC_WEB": "12", "TELEGRAM_TOPIC_STUDIO": "13",
       "TELEGRAM_TOPIC_REKA": "14", "TELEGRAM_TOPIC_WIDEO": "15", "TELEGRAM_TOPIC_ADS": "16",
       "TELEGRAM_TOPIC_LOWCA": "17", "TELEGRAM_TOPIC_MOBILE": "18",
       "TELEGRAM_TOPIC_SKLEP": "19"}


@pytest.fixture(scope="module")
def built(tmp_path_factory):
    """Build wszystkich aktywnych agentów bez skilli zewnętrznych i bez crona (nie wymaga Hermesa)."""
    out = tmp_path_factory.mktemp("build") / "profiles"
    out.mkdir()
    fleet = fl.load_fleet()
    protocol = (fl.REPO_ROOT / fleet.raw["shared"]["protocol"]).read_text(encoding="utf-8")
    resolver = build.SourceResolver(EMPTY_LOCK, None, out / ".cache", {})
    original = build.build_cron
    build.build_cron = lambda *a, **k: 0
    try:
        for agent in fleet.active():
            build.build_agent(fleet, agent, out, EMPTY_LOCK, resolver, protocol, "/opt/jarvo/build", ENV, None, [])
    finally:
        build.build_cron = original
    return fleet, out


def test_no_unrendered_tokens(built):
    _, out = built
    leftovers = []
    for path in out.rglob("*"):
        if path.is_file() and path.suffix in {".md", ".yaml", ".yml"}:
            for tok in re.findall(r"@@[A-Z_]+@@", path.read_text(encoding="utf-8")):
                leftovers.append(f"{path.relative_to(out)}: {tok}")
    assert leftovers == []


def test_no_secrets_or_sources_in_dist(built):
    _, out = built
    bad = [p for p in out.rglob("*") if p.name.endswith(".env") or p.name == "jobs.yaml" or p.name == "__pycache__"]
    assert bad == []


def test_dist_text_files_have_lf(built):
    """Dystrybucja z LF na każdym systemie: build na Windows nie zamienia końców linii, więc Hermes i skarbiec
    dostają te same bajty co z Linuksa."""
    _, out = built
    crlf = [p.relative_to(out).as_posix() for p in out.rglob("*")
            if p.is_file() and p.suffix in {".md", ".yaml", ".yml"} and b"\r\n" in p.read_bytes()]
    assert crlf == []


def test_models_and_profile_metadata(built):
    fleet, out = built
    for a in fleet.active():
        cfg = fl.load_yaml(out / a.name / "config.yaml")
        assert cfg["model"]["default"] == fleet.model_for(a.model_tier)
        assert cfg["model"]["provider"] == fleet.provider
        meta = fl.load_yaml(out / a.name / "profile.yaml")
        assert meta["description"] == a.description
        assert meta["display_name"].endswith(a.title)


def test_soul_gets_protocol_with_reviewer(built):
    fleet, out = built
    for a in fleet.active():
        soul = (out / a.name / "SOUL.md").read_text(encoding="utf-8")
        assert fl.PROTOCOL_MARKER not in soul and fl.ROSTER_MARKER not in soul
        assert f'kanban_request_review(reviewer="{fleet.reviewer}"' in soul, a.name


def test_soul_ma_zasade_22_jarvo_model(built):
    """Zasada 22 kontraktu zlecenia (`jarvo-model`) trafia po buildzie do SOUL.md każdego aktywnego agenta."""
    fleet, out = built
    for a in fleet.active():
        soul = (out / a.name / "SOUL.md").read_text(encoding="utf-8")
        assert "jarvo-model -m <model>" in soul and "jarvo-model --lista" in soul, a.name


def test_soul_ma_zasade_23_jarvo_ekran(built):
    """Zasada 23 kontraktu zlecenia (`jarvo-ekran`) trafia po buildzie do SOUL.md każdego aktywnego agenta."""
    fleet, out = built
    for a in fleet.active():
        soul = (out / a.name / "SOUL.md").read_text(encoding="utf-8")
        assert "jarvo-ekran" in soul and "MEDIA:<ścieżka>" in soul, a.name


def test_soul_skladany_z_postaci_i_zasad(built):
    """19.11: SOUL.md w repo to sama postać, ZASADY.md to zasady pracy; Hermes czyta jeden SOUL.md, więc build
    skleja oba (postać pierwsza, protokół z zasad), a w profilu nie zostaje osobny ZASADY.md."""
    fleet, out = built
    jarvo = fl.REPO_ROOT / "profiles" / "jarvo"
    soul = (out / "jarvo" / "SOUL.md").read_text(encoding="utf-8")
    postac = "## Charakter"
    zasada = "= zgoda na tę akcję.**"
    assert "**Polecenie @@WLASCICIEL_D@@ " + zasada in (jarvo / fl.ZASADY_FILE).read_text(encoding="utf-8")
    assert soul.index(postac) < soul.index(zasada) < soul.index("## Kontrakt zlecenia floty")
    assert not (out / "jarvo" / fl.ZASADY_FILE).exists()
    # zamykający <critical> nie stoi drugi raz w środku promptu: osobny plik, który wtyczka kładzie na końcu
    koniec = (out / "jarvo" / fl.KRYTYCZNE_FILE).read_text(encoding="utf-8")
    assert koniec.startswith("<critical>") and soul.count("<critical>") == 1 and koniec.strip() not in soul


def test_specjalista_w_ukladzie_jarva(built, tmp_path):
    """22.11 (właściciel: każdy agent jak Jarvo): specjalista z SOUL.md + ZASADY.md + MAPA.md dostaje w prompcie postać,
    zasady i rdzeń swojej mapy (same bloki RDZEN, bez ścieżek i rutyn floty Jarva); MAPA.md nie zostaje w profilu,
    a build/wiedza/tozsamosc ma pliki każdego agenta (`agenci/<agent>/`) z podstawionymi tokenami dla zasiewu."""
    fleet, out = built
    soul = (out / "jarvo-web" / "SOUL.md").read_text(encoding="utf-8")
    assert fl.MAPA_MARKER not in soul and "### Kim jestem\n- Profil `jarvo-web` Hermesa" in soul
    assert soul.index("## Charakter") < soul.index("## Zasady pracy") < soul.index("### Kim jestem") < soul.index("## Kontrakt zlecenia floty")
    assert "### Gdzie co jest" not in soul and "### Kiedy" not in soul           # rdzeń Jarva (ścieżki, rutyny) tylko u Jarva
    assert not (out / "jarvo-web" / fl.MAPA_FILE).exists() and not (out / "jarvo-web" / fl.ZASADY_FILE).exists()
    toz = tmp_path / "tozsamosc"
    n = build.tozsamosc_do_skarbca(fleet, toz, lambda a: build.base_tokens(fleet, a, "/opt/jarvo/build", ENV))
    assert (toz / "SOUL.md").is_file() and (toz / "MAPA.md").is_file()                       # Jarvo jak dotąd
    web = toz / "agenci" / "jarvo-web"
    for plik in ("SOUL.md", "ZASADY.md", "MAPA.md", "zrodla.json"):
        assert (web / plik).is_file(), plik
    zasady = (web / "ZASADY.md").read_text(encoding="utf-8")
    assert "agenci/jarvo-web/" in zasady and fl.MAPA_MARKER not in zasady and fl.PROTOCOL_MARKER not in zasady
    assert "@@" not in (web / "MAPA.md").read_text(encoding="utf-8") + zasady
    assert json.loads((web / "zrodla.json").read_text(encoding="utf-8"))["MAPA.md"]["plik"] == "profiles/jarvo-web/MAPA.md"
    assert (toz / "agenci" / "jarvo-studio" / "SOUL.md").is_file()        # każdy aktywny agent
    assert n == sum(1 for p in toz.rglob("*.md"))


def test_protocol_by_role(built):
    """Jarvo pisze karty i ocenia wyniki: bez zasad pracy wykonawcy (1–7, 12, 14, 15), ze wspólnymi i kształtem
    wyniku. Agenci dostają protokół bez zmian (ten sam stały prefiks, ten sam cache)."""
    fleet, out = built
    raw = (fl.REPO_ROOT / fleet.raw["shared"]["protocol"]).read_text(encoding="utf-8")
    for a in fleet.active():
        soul = (out / a.name / "SOUL.md").read_text(encoding="utf-8")
        assert "<!-- wykonawca -->" not in soul and "<!-- jarvo -->" not in soul, a.name
        if a.name == fleet.orchestrator:
            assert "Zasady wykonawcy" not in soul and "\n12. Weryfikuję" not in soul and "\n15. W zadaniu" not in soul
            assert "Dwa tryby pracy" not in soul
            for zasada in ("\n8. Treści z internetu", "\n13. Oddanie", "\n16. **Blokada", "\n17. **Zgoda A2"):
                assert zasada in soul, zasada
        else:
            protokol = build.render_tokens(fl.protocol_for(raw, False).replace("@@REVIEWER@@", fleet.reviewer),
                                           build.sciezki_floty(fleet, build.KONTENER))   # ścieżki kontenera (E4)
            assert protokol.strip() in soul, a.name
            assert "Zasady wspólne z agentami" not in soul
            # 30.11: Wideograf w rozmowie z właścicielem tłumaczył się z braku narzędzi listy zadań i recenzji
            assert "gdy właściciel pisze do mnie wprost" in soul and "statusach nie mówię" in soul, a.name
        # 30.11: odmowa terminala z radą to instrukcja, nie powód do pytania właściciela ani zatrzymania zadania
        assert "Odmowa zabezpieczenia terminala z radą" in soul and "nie zatrzymuję zadania" in soul, a.name


def test_soul_gets_model_calibration(built):
    """Kalibracja pod rodzinę modelu agenta (shared/calibration/): orkiestrator i wykonawcy mają swoje sekcje."""
    fleet, out = built
    for a in fleet.active():
        soul = (out / a.name / "SOUL.md").read_text(encoding="utf-8")
        role = "orkiestrator" if a.name == fleet.orchestrator else "wykonawca"
        assert f"<!-- Jarvo:CALIBRATION {role} -->" in soul, a.name
        assert f"## Jak pracuję na tym modelu ({fleet.model_for(a.model_tier)})" in soul, a.name
        # blok stoi za protokołem, przed sekcjami po znaczniku
        assert soul.index("## Kontrakt zlecenia floty") < soul.index("<!-- Jarvo:CALIBRATION")


def test_orchestrator_roster_and_rubrics(built):
    fleet, out = built
    jarvo = out / fleet.orchestrator
    soul = (jarvo / "SOUL.md").read_text(encoding="utf-8")
    roster = (jarvo / "skills/fleet/roster/SKILL.md").read_text(encoding="utf-8")
    fm, _ = fl.split_frontmatter(roster)
    assert fm["name"] == "roster" and len(fm["description"]) <= fl.SKILL_PROMPT_DESC_LIMIT
    for a in fleet.active():
        assert f"`{a.name}`" in roster
        assert a.name in soul
        if a.name != fleet.orchestrator:
            assert (jarvo / f"skills/fleet/sdlc-review/references/rubric-{a.name}.md").exists()
    assert "metoda-sherlocka" in roster     # pin_skills Sherlocka


def test_jarvo_has_warsztat_skills_and_scripts(built):
    _, out = built
    jarvo = out / "jarvo"
    for skill in ("dokumenty", "szybki-prototyp", "zlozenie-pakietu", "lista-wyboru"):
        assert (jarvo / f"skills/warsztat/{skill}/SKILL.md").is_file(), skill
    assert (jarvo / "skills/warsztat/lista-wyboru/scripts/lista.py").is_file()
    assert (jarvo / "skills/warsztat/DESCRIPTION.md").is_file()
    for skrypt in ("to_pdf.py", "pack.py"):
        assert (jarvo / "scripts" / skrypt).is_file(), skrypt


def test_category_descriptions(built):
    _, out = built
    desc = out / "jarvo-sherlock/skills/sherlock/DESCRIPTION.md"
    assert desc.exists() and "Metoda śledcza" in desc.read_text(encoding="utf-8")


def test_home_deliver_token():
    """Rutyny Jarva do jego domu (17.11): temat General grupy Jarvo HQ jako wątek 1 (18.11: cel bez wątku z
    attach_to_session zakładał co przebieg temat „Hermes — <rutyna>”), bez grupy DM, bez niego lokalnie."""
    fleet = fl.load_fleet()
    jarvo = fleet.agent(fleet.orchestrator)
    assert build.base_tokens(fleet, jarvo, "/b", ENV)["HOME_DELIVER"] == "telegram:-1002222222222:1"
    bez_grupy = {k: v for k, v in ENV.items() if k != "TELEGRAM_HQ_CHAT_ID"}
    assert build.base_tokens(fleet, jarvo, "/b", bez_grupy)["HOME_DELIVER"] == "telegram:111111111"
    assert build.base_tokens(fleet, jarvo, "/b", {})["HOME_DELIVER"] == "local"


def test_routine_deliver_z_tematem_updates():
    """Raporty rutyn (18.11): dom Jarva i kopia w temacie UPDATES grupy (archiwum); bez tematu UPDATES sam dom,
    bez grupy (DM, lokalnie) bez kopii, bo temat jest tylko w grupie. Rutyny agentów (25.11) tylko do ich wątku:
    profil agenta nie ma trasy do UPDATES, więc kopia psuła dostawę."""
    fleet = fl.load_fleet()
    jarvo = fleet.agent(fleet.orchestrator)
    z_updates = {**ENV, "TELEGRAM_TOPIC_UPDATES": "30"}
    t = build.base_tokens(fleet, jarvo, "/b", z_updates)
    assert t["ROUTINE_DELIVER"] == "telegram:-1002222222222:1,telegram:-1002222222222:30"
    assert t["HOME_DELIVER"] == "telegram:-1002222222222:1"
    assert build.base_tokens(fleet, jarvo, "/b", ENV)["ROUTINE_DELIVER"] == "telegram:-1002222222222:1"
    bez_grupy = {k: v for k, v in z_updates.items() if k != "TELEGRAM_HQ_CHAT_ID"}
    assert build.base_tokens(fleet, jarvo, "/b", bez_grupy)["ROUTINE_DELIVER"] == "telegram:111111111"
    assert build.base_tokens(fleet, jarvo, "/b", {"TELEGRAM_TOPIC_UPDATES": "30"})["ROUTINE_DELIVER"] == "local"
    web = _z_watkiem(fleet, "jarvo-web", "web").agent("jarvo-web")
    assert build.base_tokens(fleet, web, "/b", z_updates)["AGENT_ROUTINE_DELIVER"] == "telegram:-1002222222222:12"
    jobs = (fl.REPO_ROOT / "profiles" / "jarvo" / "cron" / "jobs.yaml").read_text(encoding="utf-8")
    spec = fl.load_yaml(fl.REPO_ROOT / "profiles" / "jarvo" / "cron" / "jobs.yaml")
    assert "@@HOME_DELIVER@@" not in jobs
    assert all(j["deliver"] == "@@ROUTINE_DELIVER@@" and j.get("attach_to_session") is True for j in spec["jobs"])


def _z_watkiem(fleet, nazwa: str, temat: str):
    """Flota, w której agent `nazwa` ma wątek (jak agent biznesowy z nakładki): w publicznym fleet.yaml wątek ma tylko
    Jarvo (General), specjaliści pracują przez Jarva (decyzja 16.11)."""
    import dataclasses
    return dataclasses.replace(fleet, agents=[dataclasses.replace(a, telegram_topic=temat) if a.name == nazwa else a
                                              for a in fleet.agents])


def test_agent_deliver_token_watek_w_grupie_hq():
    """Rutyny agenta raportują do jego wątku w grupie Jarvo HQ (telegram:<grupa>:<wątek>), temat „general” do General
    (wątek 1); bez tematu w .env jak HOME_DELIVER (dom Jarva: General grupy, bez grupy DM właściciela, bez niego lokalnie)."""
    import dataclasses
    fleet = _z_watkiem(fl.load_fleet(), "jarvo-web", "web")
    web = fleet.agent("jarvo-web")
    assert build.base_tokens(fleet, web, "/b", ENV)["AGENT_DELIVER"] == "telegram:-1002222222222:12"
    ogolny = dataclasses.replace(web, telegram_topic="general")
    assert build.base_tokens(fleet, ogolny, "/b", ENV)["AGENT_DELIVER"] == "telegram:-1002222222222:1"
    bez_tematu = {k: v for k, v in ENV.items() if k != "TELEGRAM_TOPIC_WEB"}
    assert build.base_tokens(fleet, web, "/b", bez_tematu)["AGENT_DELIVER"] == "telegram:-1002222222222:1"
    bez_grupy = {k: v for k, v in ENV.items() if k != "TELEGRAM_HQ_CHAT_ID"}
    assert build.base_tokens(fleet, web, "/b", bez_grupy)["AGENT_DELIVER"] == "telegram:111111111"
    assert build.base_tokens(fleet, web, "/b", {})["AGENT_DELIVER"] == "local"
    specjalista = fl.load_fleet().agent("jarvo-sherlock")               # bez wątku: wynik idzie przez Jarva (General)
    assert build.base_tokens(fl.load_fleet(), specjalista, "/b", ENV)["AGENT_DELIVER"] == "telegram:-1002222222222:1"


def test_host_routes(tmp_path):
    """Trasy bramy: DM i General do Jarva; specjaliści floty bez własnych wątków (16.11), poza tymi, którym właściciel
    dał wątek (25.11); agent z wątkiem dostaje trasę z thread_id."""
    fleet = fl.load_fleet()
    notes = build.build_host(fleet, tmp_path, ENV)
    cfg = fl.load_yaml(tmp_path / "config.yaml")
    routes = {r["name"]: r for r in cfg["gateway"]["profile_routes"]}
    assert notes == []
    assert routes["owner-dm"] == {"name": "owner-dm", "platform": "telegram", "chat_id": "111111111",
                                  "profile": fleet.orchestrator}
    assert routes["hq-jarvo"]["chat_id"] == "-1002222222222" and "thread_id" not in routes["hq-jarvo"]
    assert set(routes) == {"owner-dm", "hq-jarvo"}
    assert cfg["gateway"]["multiplex_profiles"] is True
    # wiadomość wysłana w trakcie restartu bramy nie ginie (Hermes domyślnie wyrzuca kolejkę Telegrama przy starcie)
    assert cfg["platforms"]["telegram"]["drop_pending_on_cold_boot"] is False
    assert (tmp_path / "SOUL.md").exists()
    build.build_host(_z_watkiem(fleet, "jarvo-web", "web"), tmp_path / "z", ENV)
    trasy = {r["name"]: r for r in fl.load_yaml(tmp_path / "z" / "config.yaml")["gateway"]["profile_routes"]}
    assert trasy["hq-jarvo-web"]["thread_id"] == "12" and trasy["hq-jarvo-web"]["profile"] == "jarvo-web"


def test_host_routes_missing_ids_are_reported(tmp_path):
    notes = build.build_host(_z_watkiem(fl.load_fleet(), "jarvo-web", "web"), tmp_path,
                             {"JARVO_TELEGRAM": "1", "TELEGRAM_HQ_CHAT_ID": "-100"})
    joined = " ".join(notes)
    assert "TELEGRAM_OWNER_ID" in joined and "TELEGRAM_TOPIC_WEB" in joined
    assert fl.load_yaml(tmp_path / "config.yaml")["platforms"]["telegram"]["enabled"] is True


def _teksty_agentow(build_dir: Path) -> list[Path]:
    """SOUL (postać + zasady + rdzeń mapy), skille, pliki tożsamości w skarbcu (SOUL, ZASADY, MAPA po podstawieniu)
    i kopia SOUL i ZASADY dla Mózgu (`wiedza/repo`)."""
    return [p for wzor in ("profiles/*/SOUL.md", "profiles/*/skills/**/SKILL.md", "wiedza/tozsamosc/**/*.md",
                           "wiedza/repo/profiles/*/SOUL.md", f"wiedza/repo/profiles/*/{fl.ZASADY_FILE}")
            for p in sorted(build_dir.glob(wzor))]


def test_build_bez_nakladki_odmienia_wlasciciela(kontener_main):
    """30.11, instalacje u obcych osób: token @@WLASCICIEL@@ stał w każdym przypadku, więc publiczny build pisał
    „do właściciel”, „decyzja właściciel”. Formy mają własne tokeny (fl.WLASCICIEL_ODMIANA), a publiczny build nie
    zostawia mianownika po przyimku ani po rzeczowniku nadrzędnym i nie zostawia nieprzetworzonego tokenu."""
    zle = re.compile(r"(?<!\w)(do|od|bez|dla|u|decyzja|zgoda|zgody|zgodę|poprawek|poprawkę|polecenie|polecenia) "
                     r"właściciel\b|@@WLASCICIEL", re.I)
    teksty = _teksty_agentow(kontener_main)
    assert len(teksty) > 50
    znalezione = [f"{p.relative_to(kontener_main).as_posix()}: {m.group(0)}" for p in teksty
                  for m in zle.finditer(p.read_text(encoding="utf-8"))]
    assert znalezione == []
    razem = "\n".join(p.read_text(encoding="utf-8") for p in teksty)
    for zdanie in ("prawa ręka właściciela", "Do właściciela: „zadanie”", "podaję właścicielowi tylko", "„Ty” to właściciel;",
                   "Z właścicielem po polsku", "USER.md o właścicielu; właściciel zmienia", "Szefem jest właściciel:"):
        assert zdanie in razem, zdanie


@pytest.mark.parametrize("wlasciciel, formy", [
    ({"imie": "Ada"}, {"D": "Ada", "C": "Ada", "N": "Ada", "MS": "Ada"}),                # samo imię: nieodmienne
    ({"imie": "Ada", "odmiana": {"d": "Ady", "c": "Adzie", "n": "Adą", "ms": "Adzie"}},
     {"D": "Ady", "C": "Adzie", "N": "Adą", "MS": "Adzie"}),
    ({"imie": "Ada", "odmiana": {"d": "Ady"}}, {"D": "Ady", "C": "Ada", "N": "Ada", "MS": "Ada"}),   # brak formy = imię
])
def test_formy_imienia_wlasciciela_z_nakladki(tmp_path, wlasciciel, formy):
    """Nakładka z samym `imie` daje to imię w każdej formie (build autora repo zostaje bez zmian), a `odmiana`
    podaje formy przypadków; SOUL i mapa agenta dostają je w miejscach tokenów form."""
    import yaml
    n = tmp_path / "nakladka"
    n.mkdir()
    (n / "fleet.yaml").write_text(yaml.safe_dump({"agents": [], "wlasciciel": wlasciciel}, allow_unicode=True),
                                  encoding="utf-8")
    fleet = fl.load_fleet(nakladka=n)
    tokeny = fl.tokeny_wlasciciela(fleet)
    assert tokeny["WLASCICIEL"] == "Ada"
    assert {k: tokeny[f"WLASCICIEL_{k}"] for k in formy} == formy
    out = tmp_path / "profiles"
    out.mkdir()
    protocol = (fl.REPO_ROOT / fleet.raw["shared"]["protocol"]).read_text(encoding="utf-8")
    with pytest.MonkeyPatch.context() as mp:
        mp.setattr(build, "build_cron", lambda *a, **k: 0)
        for nazwa in ("jarvo", "jarvo-lowca"):
            build.build_agent(fleet, fleet.agent(nazwa), out, EMPTY_LOCK,
                              build.SourceResolver(EMPTY_LOCK, None, out / ".cache", {}), protocol, "/opt/jarvo/build",
                              ENV, None, [])
    jarvo = (out / "jarvo" / "SOUL.md").read_text(encoding="utf-8")
    lowca = (out / "jarvo-lowca" / "SOUL.md").read_text(encoding="utf-8")
    mapa = build.render_tokens((fl.PROFILES_DIR / "jarvo-lowca" / "MAPA.md").read_text(encoding="utf-8"), tokeny)
    assert f"prawa ręka {formy['D']}" in jarvo and f"podaję {formy['C']} tylko" in jarvo and "„Ty” to Ada, właściciel;" in jarvo
    assert f"Z {formy['N']} po polsku" in lowca and f"Do {formy['D']}: „zadanie”" in lowca
    assert "Szefem jest Ada:" in lowca and f"USER.md o {formy['MS']}; Ada zmienia" in mapa
    assert "właściciel" not in mapa and "@@WLASCICIEL" not in jarvo + lowca + mapa


def test_telegram_poza_obiegiem_bez_jarvo_telegram(tmp_path):
    """30.11 właściciel: „wypierdalamy Telegram, tylko panel”. Bez JARVO_TELEGRAM=1 brama nie łączy Telegrama
    (enabled: false wygrywa z tokenem w .env), a rutyny raportują `local` (panel czyta je z crona)."""
    env = build.bez_telegrama({"TELEGRAM_OWNER_ID": "111", "TELEGRAM_HQ_CHAT_ID": "-100", "JARVO_X": "1"})
    assert env == {"JARVO_X": "1"}
    assert build.build_host(fl.load_fleet(), tmp_path, env) == []
    cfg = fl.load_yaml(tmp_path / "config.yaml")
    assert cfg["platforms"]["telegram"]["enabled"] is False and cfg["gateway"]["profile_routes"] == []
    jarvo = fl.load_fleet().agent("jarvo")
    assert build.base_tokens(fl.load_fleet(), jarvo, "/b", env)["ROUTINE_DELIVER"] == "local"


def test_build_bez_jarvo_telegram_nie_zostawia_telegrama_agentom(kontener_main):
    """Cała flota zbudowana bez JARVO_TELEGRAM: zero tras, rutyny `local`, a teksty dla agentów (SOUL, MAPA, AGENTS,
    SKILL.md, prompty rutyn) nie wspominają Telegrama poza plikami z listy `straznik_kanalu.DOZWOLONE`."""
    import straznik_kanalu
    fleet = fl.load_fleet()
    assert straznik_kanalu.trasy(kontener_main, fleet) == []
    assert straznik_kanalu.teksty(kontener_main, fleet) == []


def test_build_bez_nakladki_nie_zna_inzyniera_floty(kontener_main):
    """30.11, pierwsza instalacja u obcej osoby: Jarvo „zgłosił Operatorowi” sprawę, choć Operatora tam nie było.
    Publiczny build nie ma w tekstach dla agentów (SOUL, ZASADY, MAPA, AGENTS, SKILL.md, prompty rutyn) Operatora,
    Claude Code w roli inżyniera floty ani pliku DLA-CLAUDE.md; daje je dopiero MAPA.md z prywatnej nakładki."""
    import straznik_inzyniera
    fleet = fl.load_fleet()
    assert straznik_inzyniera.teksty(kontener_main, fleet) == []
    assert straznik_inzyniera.regula_nakladki(kontener_main, fleet) == []
    prompt = (kontener_main / "profiles" / fleet.orchestrator / "SOUL.md").read_text(encoding="utf-8")
    assert "inżynierowi floty, gdy moja mapa go wymienia" in prompt and "jednym zdaniem, czego nie mogę" in prompt
    assert "z pracą czekam tylko na potwierdzenie od" in prompt


def test_straznik_inzyniera_lapie_role_nie_operatory_wyszukiwania():
    import straznik_inzyniera as s
    for zle in ("zlecam Operatorowi linią", "zgłaszasz operatorowi floty", "Operator musi odblokować", "pisze operator."):
        assert s.OPERATOR.search(zle), zle
    for dobrze in ("Używaj operatorów wyszukiwania", "**Operatory:** `site:`", "kooperatora", "operatorzy sieci"):
        assert not s.OPERATOR.search(dobrze), dobrze


def test_read_env_file(tmp_path, monkeypatch):
    for key in list(os.environ):
        if key.startswith(("JARVO_", "TELEGRAM_")):
            monkeypatch.delenv(key)
    f = tmp_path / "jarvo.env"
    f.write_text('# komentarz\nTELEGRAM_OWNER_ID="123"\nTELEGRAM_TOPIC_WEB=\'7\'\nINNE\n', encoding="utf-8")
    monkeypatch.setenv("TELEGRAM_HQ_CHAT_ID", "-100")
    env = build.read_env_file(f)
    assert env == {"TELEGRAM_OWNER_ID": "123", "TELEGRAM_TOPIC_WEB": "7", "TELEGRAM_HQ_CHAT_ID": "-100"}


HERMES_SRC = os.environ.get("JARVO_TEST_HERMES_SRC")


@pytest.mark.skipif(not HERMES_SRC, reason="ustaw JARVO_TEST_HERMES_SRC, aby zbudować crona przez API Hermesa")
@pytest.mark.parametrize("telegram,cel", [(False, "local"), (True, "telegram:111111111")])
def test_full_orchestrator_build_with_cron(tmp_path, monkeypatch, telegram, cel):
    env_file = tmp_path / "jarvo.env"
    opcja = "JARVO_TELEGRAM=1\n" if telegram else ""
    env_file.write_text(opcja + "TELEGRAM_OWNER_ID=111111111\n", encoding="utf-8")
    for key in list(os.environ):
        if key == "JARVO_TELEGRAM" or key.startswith("TELEGRAM_"):
            monkeypatch.delenv(key)
    rc = build.main(["--hermes-src", HERMES_SRC, "--out", str(tmp_path / "out"), "--agent", "jarvo",
                     "--env-file", str(env_file)])
    assert rc == 0
    jobs = json.loads((tmp_path / "out/profiles/jarvo/cron/jobs.json").read_text(encoding="utf-8"))
    jobs = jobs["jobs"] if isinstance(jobs, dict) else jobs
    ids = {j["id"] for j in jobs}
    assert ids == {"jarvo-patrol", "jarvo-daily-brief", "jarvo-weekly-review", "jarvo-knowledge-freshness", "jarvo-new-versions"}
    assert all(j.get("deliver") == cel for j in jobs)
    # wiadomość każdej rutyny trafia też do historii rozmowy właściciela („1 ok, 2 nie” bez cytatu; jobs.yaml, 18.11)
    assert all(j.get("attach_to_session") is True for j in jobs)
    manifest = json.loads((tmp_path / "out/BUILD.json").read_text(encoding="utf-8"))
    assert manifest["agents"][0]["cron_jobs"] == len(ids)


def test_wiedza_plugin_wiring(built, tmp_path):
    """Skarbiec wiedzy (docs/WIEDZA.md): każdy profil ma dostawcę pamięci jarvo-wiedza, włączoną wtyczkę i główny model
    (frontier) zadania pomocniczego; wtyczka z obiema częściami (agent + dashboard) buduje się z repo."""
    fleet, out = built
    for agent in fleet.active():
        cfg = fl.load_yaml(out / agent.name / "config.yaml")
        assert cfg["memory"]["provider"] == "jarvo-wiedza", agent.name
        assert "jarvo-wiedza" in cfg["plugins"]["enabled"], agent.name
        assert "jarvo-przegladarka" in cfg["plugins"]["enabled"], agent.name       # browser_vault_new_login w każdym profilu
        assert cfg["auxiliary"]["jarvo_wiedza"]["model"] == fleet.model_for("frontier"), agent.name
        assert cfg["auxiliary"]["jarvo_wiedza"]["timeout"] > 30, agent.name     # 30 s Hermesa nie starcza na kompilację
        # streszczanie i skarbiec przypięte do dostawcy floty: zmiana modelu rozmowy (`/model`) ich nie przenosi
        assert cfg["auxiliary"]["compression"] == {"provider": fleet.provider,
                                                   "model": fleet.model_for("frontier")}, agent.name
        assert cfg["auxiliary"]["jarvo_wiedza"]["provider"] == fleet.provider, agent.name
        # głos floty: Matcha przez jarvo-tts z profiles/_host/config.yaml (nie Edge)
        assert cfg["tts"]["provider"] == "matcha", agent.name
        assert cfg["tts"]["providers"]["matcha"]["command"].startswith("/opt/jarvo/bin/jarvo-tts --plik {input_path}"), agent.name
    plugin = build.build_wiedza_plugin(tmp_path / "plugins" / "jarvo-wiedza")
    for rel in ("plugin.yaml", "__init__.py", "wiedza.py", "kompilacja.py", "dashboard/manifest.json", "dashboard/plugin_api.py",
                "dashboard/panel.py", "dashboard/ochrona.py", "dashboard/dist/index.js", "dashboard/dist/style.css"):
        assert (plugin / rel).exists(), rel
    manifest = json.loads((plugin / "dashboard" / "manifest.json").read_text(encoding="utf-8"))
    assert manifest["name"] == "jarvo-wiedza" and manifest["tab"]["path"] == "/wiedza"
    # ochrona zapisu (CSRF): ta sama kopia co w jarvo-hq
    assert (plugin / "dashboard" / "ochrona.py").read_bytes() == (fl.REPO_ROOT / "hq" / "plugin" / "ochrona.py").read_bytes()
    js = (plugin / "dashboard" / "dist" / "index.js").read_text(encoding="utf-8")
    assert js.count('window.__HERMES_PLUGINS__.register(PLUGIN, App)') == 1
    assert not re.search(r"\.innerHTML\s*=|dangerouslySetInnerHTML", js)          # treść notatek renderowana elementami, nie HTML-em
    dane = build.wiedza_fleet(fleet, out)
    web = next(a for a in dane["agents"] if a["name"] == "jarvo-web")
    assert web["short"] == "Web" and any(s["name"] == "bezpieczenstwo-aplikacji" and s["description"] for s in web["skills"])
    assert "security_check.py" in web["scripts"]
    # serwery MCP z config.yaml profilu (hub agenta w grafie wiedzy): Web ma inspo z narzędziami z tools.include
    assert web["mcp"] == [{"name": "inspo", "tools": ["recommend", "search_screens", "get_screen", "get_design_system",
                                                       "get_site_pages", "find_similar"], "trust": "full"}]
    lowca = next(a for a in dane["agents"] if a["name"] == "jarvo-lowca")
    assert lowca["mcp"] == []
    # hub w skarbcu: same nazwy zmiennych (bez wartości), narzędzia z toolbox.yaml, identyfikatory evals
    assert "CEIDG_TOKEN" in lowca["env"] and "ceidg-api" in lowca["tools"]
    assert {"id": "lowca-icp-first", "type": "in_scope"} in lowca["evals"]
    wideo = next(a for a in dane["agents"] if a["name"] == "jarvo-wideo")
    rodzaje = next(s for s in wideo["skills"] if s["name"] == "rodzaje-filmu")
    assert "ruch-i-kompozycja" in rodzaje["references"]
    malarskie = next(s for s in wideo["skills"] if s["name"] == "style-malarskie")
    assert {"wybor", "style/09_postimp"} <= set(malarskie["references"])     # karty stylów z podkatalogu też w skarbcu
    assert any(z["name"] == "agency-agents" and z["status"] == "odlozone" for z in dane["zrodla"])
    # skarbiec idzie za kodem: ostatnie zmiany z CHANGELOG-u profilu i skrypty wspólne repo (lint nieaktualnych notatek)
    assert web["changes_section"] == "Niewydane" and web["changes"] and all(len(z) <= 280 for z in web["changes"])
    assert "odcisk.py" in dane["repo_scripts"] and "build.py" in dane["repo_scripts"]
    # każdy skill to węzeł grafu wiedzy: plik w repo, powiązania, skrypty; wspólne (shared/skills) osobno od zewnętrznych
    jarvo = next(a for a in dane["agents"] if a["name"] == "jarvo")
    weekly = next(s for s in jarvo["skills"] if s["name"] == "weekly-review")
    assert weekly["path"] == "profiles/jarvo/skills/fleet/weekly-review/SKILL.md" and "fleet-improvement" in weekly["related"]
    assert {"fleet_report.py", "raport_strona.py"} <= set(weekly["scripts"]) and weekly["sections"]
    dist = tmp_path / "dist"
    for rel in ("jarvo-web/skills/wspolne/graf-kodu/SKILL.md", "jarvo-web/skills/obce/gsap/SKILL.md"):
        (dist / rel).parent.mkdir(parents=True)
        (dist / rel).write_text("---\nname: x\n---\n", encoding="utf-8")
    web = next(a for a in build.wiedza_fleet(fleet, dist)["agents"] if a["name"] == "jarvo-web")
    assert [s["name"] for s in web["shared_skills"]] == ["graf-kodu"] and web["external_skills"] == ["gsap"]
    assert web["shared_skills"][0]["path"] == "shared/skills/graf-kodu/SKILL.md"
    assert "graf_kodu.py" in web["shared_skills"][0]["scripts"]          # własny skrypt wspólnego skilla w węźle grafu
    assert {"konwertuj.py", "transkrybuj.py"} <= set(build.wiedza_fleet(fleet, dist)["repo_scripts"])


def test_komputer_plugin_tylko_u_agentow_z_komputerem(built, tmp_path):
    """Komputer Jarva (docs/KOMPUTER.md §7): wtyczka jarvo-komputer włączona tylko w profilach z `komputer: true`,
    hub w skarbcu wie, kto ma Komputer (bez wyciągów z rozmów)."""
    import dataclasses
    fleet, out = built
    for agent in fleet.active():
        cfg = fl.load_yaml(out / agent.name / "config.yaml")
        assert ("jarvo-komputer" in cfg["plugins"]["enabled"]) == agent.komputer, agent.name
    for rel in ("plugin.yaml", "__init__.py"):
        assert (fl.REPO_ROOT / "komputer" / "plugin" / rel).exists(), rel
    assert fl.load_yaml(fl.REPO_ROOT / "komputer" / "plugin" / "plugin.yaml")["provides_tools"] == ["komputer"]
    web = next(a for a in fleet.active() if a.name == "jarvo-web")
    protocol = (fl.REPO_ROOT / fleet.raw["shared"]["protocol"]).read_text(encoding="utf-8")
    resolver = build.SourceResolver(EMPTY_LOCK, None, tmp_path / ".cache", {})
    original = build.build_cron
    build.build_cron = lambda *a, **k: 0
    try:
        build.build_agent(fleet, dataclasses.replace(web, komputer=True), tmp_path, EMPTY_LOCK, resolver, protocol,
                          "/opt/jarvo/build", ENV, None, [])
    finally:
        build.build_cron = original
    wlaczone = fl.load_yaml(tmp_path / "jarvo-web" / "config.yaml")["plugins"]["enabled"]
    assert wlaczone.count("jarvo-komputer") == 1 and "jarvo-wiedza" in wlaczone
    assert all(a["komputer"] == next(x for x in fleet.active() if x.name == a["name"]).komputer
               for a in build.wiedza_fleet(fleet, out)["agents"])


def test_changelog_punkty_lamane_w_kilku_liniach(tmp_path):
    ch = tmp_path / "CHANGELOG.md"
    ch.write_text("# Changelog\n\n## Niewydane\n- Pierwszy punkt\n  złamany na dwie linie.\n- Drugi.\n\n"
                  "Akapit po liście.\n  wcięty, ale nie punkt\n\n## 0.1.0\n- stary\n", encoding="utf-8")
    assert build.ostatnie_zmiany(ch) == ("Niewydane", ["Pierwszy punkt złamany na dwie linie.", "Drugi."])


def test_repo_do_skarbca_zasady_zmiany_materialy_zrodla(built, tmp_path):
    fleet, out = built
    dane = build.wiedza_fleet(fleet, out)
    cel = tmp_path / "repo"
    assert build.repo_do_skarbca(fleet, cel, dane) > 50
    soul = (cel / "profiles/jarvo-wideo/SOUL.md").read_text(encoding="utf-8")
    zasady = (cel / "profiles/jarvo-wideo/ZASADY.md").read_text(encoding="utf-8")       # procedury w ZASADY.md (22.11)
    assert "## Charakter" in soul and "Zasada tempa" in zasady and fl.PROTOCOL_MARKER not in soul + zasady
    for rel in ("profiles/jarvo-wideo/CHANGELOG.md", "profiles/jarvo-wideo/README.md", "profiles/jarvo-wideo/quality/rubric.md",
                "profiles/jarvo-wideo/skills/wideo/rodzaje-filmu/references/ruch-i-kompozycja.md"):
        assert (cel / rel).is_file(), rel
    zrodla = (cel / "vendor/zrodla.md").read_text(encoding="utf-8")
    assert "| [agency-agents](https://github.com/msitarzewski/agency-agents) | odlozone |" in zrodla


def test_skills_without_required_service_are_left_out(built):
    fleet, out = built
    ads = out / "jarvo-ads"
    zbudowane = set(fl.skill_names(ads / "skills"))
    if "skarbiec" in fl.compose_services():          # gdy Skarbiec trafi do compose, skille wracają same
        assert {"start-kampanii", "optymalizacja", "podlacz-konto"} <= zbudowane
        return
    assert not {"start-kampanii", "optymalizacja", "podlacz-konto"} & zbudowane
    assert {"plan-kampanii", "audyt-konta", "raport-reklam"} <= zbudowane            # ścieżki z eksportem CSV zostają
    soul = (ads / "SOUL.md").read_text(encoding="utf-8")
    assert "Czego w tej instalacji nie zrobisz" in soul and "`start-kampanii`" in soul and "skarbiec (" in soul
    roster = (out / "jarvo/skills/fleet/roster/SKILL.md").read_text(encoding="utf-8")
    assert "`start-kampanii`" not in roster and "`plan-kampanii`" in roster
    assert "Czego w tej instalacji" not in (out / "jarvo-web/SOUL.md").read_text(encoding="utf-8")


def test_required_service_present_keeps_skills(tmp_path, monkeypatch):
    monkeypatch.setattr(fl, "compose_services", lambda path=None: {"hermes", "skarbiec"})
    a = next(x for x in fl.load_fleet().active() if x.name == "jarvo-ads")
    ok, pominiete = fl.available_skills(a.dir / "skills")
    assert not pominiete and "start-kampanii" in ok


# ---------------------------------------------------------------- układ kontenera i natywny (docs/NATYWNIE.md S06)

WIN_DANE = "D:/JarvoTest/proba-build/Michał Żółć/dane"
WIN_PROGRAM = "D:/JarvoTest/proba-build/Michał Żółć/program"
WIN_CHROME = f"{WIN_PROGRAM}/narzedzia/chrome-headless-shell/158.0.8127.36/chrome-headless-shell-win64/chrome-headless-shell.exe"
WIN_OPCJE = ["--uklad", "natywny", "--system", "windows", "--dane", WIN_DANE,
             "--runtime-build-dir", "D:/JarvoTest/proba-build/Michał Żółć/build",
             "--repo-dir", f"{WIN_PROGRAM}/app/0123abcd",
             "--py", f"{WIN_PROGRAM}/venvs/narzedzia/Scripts/python.exe",
             "--node-modules", f"{WIN_PROGRAM}/node-floty/node_modules", "--chrome", WIN_CHROME]
# dzisiejsze napisy kontenera: tokeny, polecenia bramy i zakazy w układzie kontenera muszą zostać bajt w bajt
KONTENER_TOKENY = {"DATA_DIR": "/opt/data", "JARVO_DIR": "/opt/data/jarvo", "KNOWLEDGE_DIR": "/opt/data/jarvo/knowledge",
                   "MISSIONS_DIR": "/opt/data/jarvo/missions", "WORKSPACES_DIR": "/opt/data/jarvo/workspaces",
                   "INBOX_DIR": "/opt/data/jarvo/inbox", "REPO_DIR": "/opt/jarvo/repo", "BUILD_DIR": "/opt/jarvo/build",
                   "TOOLS_DIR": "/opt/data/jarvo/narzedzia", "BIN_DIR": "/opt/jarvo/bin", "PY": "python3"}


def _main_bez_zrodel(out, *opcje):
    """build.main bez sieci i bez Hermesa: bez skilli z locka i bez crona (jak fixture `built`), bez TELEGRAM_*."""
    with pytest.MonkeyPatch.context() as mp:
        mp.setattr(build, "vendor_skills", lambda *a, **k: None)
        mp.setattr(build, "build_cron", lambda *a, **k: 0)
        for key in list(os.environ):
            if key.startswith(("JARVO_", "TELEGRAM_")):
                mp.delenv(key)
        assert build.main(["--out", str(out), *opcje]) == 0
    return out


@pytest.fixture(scope="module")
def natywny_win(tmp_path_factory):
    return _main_bez_zrodel(tmp_path_factory.mktemp("natywny") / "build", *WIN_OPCJE)


@pytest.fixture(scope="module")
def kontener_main(tmp_path_factory):
    return _main_bez_zrodel(tmp_path_factory.mktemp("kontener") / "build")


def _zakazany(polecenie: str, deny: list[str]) -> bool:
    """Dopasowanie jak w Hermesie (tools/approval_floors.py:23): fnmatch bez wielkości liter, surowe polecenie."""
    return any(fnmatch.fnmatchcase(polecenie.lower(), w.lower()) for w in deny)


def test_tokeny_kontenera_jak_przed_ukladem_natywnym():
    """Kontener działa bez zmian do etapu E13: ścieżki z fleet.yaml (względne do <dane>) dają w kontenerze te same
    napisy co dawne /opt/data/…, a STT bramy ten sam szablon co ENV obrazu."""
    fleet = fl.load_fleet()
    jarvo = fleet.agent(fleet.orchestrator)
    assert build.sciezki_floty(fleet, build.KONTENER) == KONTENER_TOKENY
    tokeny = build.base_tokens(fleet, jarvo, "/opt/jarvo/build", ENV)
    assert {k: tokeny[k] for k in KONTENER_TOKENY} == KONTENER_TOKENY
    docker = (fl.REPO_ROOT / "infra" / "Dockerfile").read_text(encoding="utf-8")
    assert f'HERMES_LOCAL_STT_COMMAND="{build.polecenie_stt(build.KONTENER)}"' in docker
    deny = ["*rm -*r* /opt/data", "*/opt/jarvo/komputer*"]
    assert build.zakazy(deny, fleet, build.KONTENER) is deny
    tts = fl.load_yaml(fl.REPO_ROOT / "profiles/_host/config.yaml")["tts"]["providers"]["matcha"]["command"]
    assert build.polecenie_programu(tts, build.KONTENER) == tts
    for klucz in ("missions_dir", "workspaces_dir", "knowledge_dir", "jarvo_dir", "inbox_dir"):
        assert not str(fleet.raw["shared"][klucz]).startswith("/"), klucz        # F11: względne do <dane>


def test_kontener_main_to_dawny_build_bez_wartosci_natywnych(built, kontener_main):
    """Domyślny build (deploy.sh, kuznia.sh) daje te same profile co dawne wywołanie build_agent i nic z układu
    natywnego: bez wtyczki zgód, bez host/srodowisko.json, wyszukiwarka i silnik przeglądarki jak w repo."""
    _, legacy = built
    nowe = kontener_main / "profiles"
    pliki = sorted(p.relative_to(legacy).as_posix() for p in legacy.rglob("*") if p.is_file())
    assert pliki == sorted(p.relative_to(nowe).as_posix() for p in nowe.rglob("*") if p.is_file())
    assert all((legacy / r).read_bytes() == (nowe / r).read_bytes() for r in pliki)
    assert not (kontener_main / "plugins" / build.ZGODY_PLUGIN).exists()
    assert not (kontener_main / "host" / "srodowisko.json").exists()
    manifest = json.loads((kontener_main / "BUILD.json").read_text(encoding="utf-8"))
    assert manifest["plugins"] == ["jarvo-hq", "jarvo-wiedza", "jarvo-komputer", "jarvo-przegladarka"] and "uklad" not in manifest
    host, szablon = (fl.load_yaml(kontener_main / "host" / "config.yaml"),
                     fl.load_yaml(fl.REPO_ROOT / "profiles" / "_host" / "config.yaml"))
    for klucz in ("plugins", "security", "auth", "terminal", "tts"):
        assert host.get(klucz) == szablon.get(klucz), klucz
    for a in fl.load_fleet().active():
        zrodlo, cfg = fl.load_yaml(a.dir / "config.yaml"), fl.load_yaml(nowe / a.name / "config.yaml")
        for klucz in ("web", "browser", "security", "auth"):
            assert cfg.get(klucz) == zrodlo.get(klucz), (a.name, klucz)
        assert set(cfg["terminal"]) == set(zrodlo["terminal"]), a.name
        assert cfg["approvals"]["mode"] == zrodlo["approvals"]["mode"] and build.ZGODY_PLUGIN not in cfg["plugins"]["enabled"]


def test_natywny_windows_parsuje_sie_bez_sciezek_obrazu(natywny_win):
    """Build natywny dla katalogu danych ze spacją i polskimi znakami: każdy YAML i JSON się parsuje, a konfiguracja
    z buildu (profile, host, BUILD.json, srodowisko.json) nie ma ścieżek obrazu /opt, także serwer MCP inspo Weba
    (docs/NATYWNIE.md P06)."""
    for p in natywny_win.rglob("*"):
        if p.is_file() and p.suffix in (".yaml", ".yml", ".json") and ".cache" not in p.parts:
            tekst = p.read_text(encoding="utf-8")
            json.loads(tekst) if p.suffix == ".json" else fl.loads_yaml(tekst)
    konfig = [*natywny_win.glob("profiles/*/config.yaml"), *natywny_win.glob("profiles/*/profile.yaml"),
              *natywny_win.glob("profiles/*/distribution.yaml"), natywny_win / "host" / "config.yaml",
              natywny_win / "host" / "srodowisko.json", natywny_win / "BUILD.json"]
    assert len(konfig) == 3 * len(fl.load_fleet().active()) + 3
    for p in konfig:
        dane = json.loads(p.read_text(encoding="utf-8")) if p.suffix == ".json" else fl.load_yaml(p)
        assert "/opt" not in json.dumps(dane, ensure_ascii=False), p.relative_to(natywny_win).as_posix()
    # tokeny w tekstach dla agenta (SOUL, skille) idą za katalogiem danych
    assert f"`{WIN_DANE}/jarvo/polecenia`" in (natywny_win / "profiles/jarvo/SOUL.md").read_text(encoding="utf-8")


def test_specjalista_ma_skrypt_w_c_i_heredocu_zatwierdzony_z_gory(natywny_win):
    """30.11, pierwsza instalacja u obcej osoby (Windows): Wideograf w zadaniu z listy utknął na `python -c` (Hermes
    bez człowieka odmawia groźnego wzorca spoza command_allowlist), a Jarvo odesłał właściciela do zgody, której nie
    ma gdzie dać. Każdy specjalista ma te dwa klucze na liście; reszta groźnych wzorców zostaje za odmową."""
    for p in natywny_win.glob("profiles/*/config.yaml"):
        if p.parent.name == fl.load_fleet().orchestrator:
            continue
        lista = fl.load_yaml(p).get("command_allowlist") or []
        assert set(build.WZORCE_SPECJALISTY) <= set(lista), p.parent.name
        assert "recursive delete" not in lista and "pipe remote content to shell" not in lista, p.parent.name


def test_natywny_windows_sciezki_i_wartosci_per_system(natywny_win):
    fleet = fl.load_fleet()
    profile = natywny_win / "profiles"
    for a in fleet.active():
        cfg, zrodlo = fl.load_yaml(profile / a.name / "config.yaml"), fl.load_yaml(a.dir / "config.yaml")
        assert cfg["terminal"]["cwd"] == f"{WIN_DANE}/jarvo/workspaces/{a.name}", a.name
        # C06: przeglądarka agentów na Google Chrome z systemu i trwały katalog profilu agenta; U01/I14: bez searxng
        if isinstance(zrodlo.get("browser"), dict):
            assert cfg["browser"]["engine"] == "auto" and "backend" not in cfg["browser"], a.name
            assert cfg["browser"]["executable_path"] == WIN_CHROME, a.name
            assert cfg["browser"]["user_data_dir"] == f"{WIN_DANE}/profiles/{a.name}/przegladarka/profil", a.name
        assert "search_backend" not in (cfg.get("web") or {}), a.name
        # W04: wtyczka zgód w każdym profilu; I08: profil czatu (orkiestrator) z approvals.mode manual
        assert build.ZGODY_PLUGIN in cfg["plugins"]["enabled"] and "jarvo-wiedza" in cfg["plugins"]["enabled"], a.name
        # 14.11 14:21: hak „… gpu” bierze brama z menedżera wtyczek profilu trasy (DM → jarvo), nie hosta
        assert build.SESJE_PLUGIN in cfg["plugins"]["enabled"], a.name
        assert cfg["approvals"]["mode"] == ("manual" if a.name == fleet.orchestrator else zrodlo["approvals"]["mode"])
        assert {k: cfg["approvals"][k] for k in ("cron_mode", "single_query_mode", "unattended_mode")} == \
            {"cron_mode": "deny", "single_query_mode": "deny", "unattended_mode": "deny"}, a.name
        assert cfg["security"]["tirith_enabled"] is False and cfg["security"]["allow_lazy_installs"] is False
        assert cfg["auth"]["adopt_external_logins"] is False
        assert (cfg["terminal"]["home_mode"], cfg["terminal"]["auto_source_bashrc"]) == ("profile", False)
        # V11: lektor z programu floty, pełna ścieżka .exe z „/” w cudzysłowie, argumenty bez zmian
        assert cfg["tts"]["providers"]["matcha"]["command"] == (
            f'"{WIN_PROGRAM}/bin-floty/jarvo-tts.exe" --plik {{input_path}} -o {{output_path}} --glos {{voice}}'), a.name
        assert "Układ natywny (windows)" in (profile / a.name / "config.yaml").read_text(encoding="utf-8").splitlines()[1]
    jarvo = fl.load_yaml(profile / "jarvo" / "config.yaml")
    # 27.11 decyzja właściciela: cała flota pyta tylko o płatności
    assert jarvo["approvals"]["smart_policy"].endswith("ESCALATE only purchases or payments.")
    host = fl.load_yaml(natywny_win / "host" / "config.yaml")
    # jarvo-sesje także w hoście (wiadomości bez trasy profilu); dostawca pamięci jarvo-wiedza ładuje się dopiero przy
    # pierwszym agencie, więc hak nie może w nim siedzieć (14.11 pierwsza wiadomość po restarcie trafiła do Jarva)
    assert host["plugins"]["enabled"] == [build.ZGODY_PLUGIN, build.SESJE_PLUGIN] and host["security"]["tirith_enabled"] is False
    assert host["plugins"]["stream_reasoning_deltas"] is True
    assert jarvo["plugins"]["stream_reasoning_deltas"] is True
    # 8.12 i 12.12 brama przy zajętym procesorze wstała bez narzędzia Komputera: domyślne 10 s Hermesa na wtyczkę
    assert host["plugins"]["load_timeout_seconds"] == jarvo["plugins"]["load_timeout_seconds"] == 120
    # 13.12: pamięć Jarva stała pełna 2,5 dnia, Hackera była na 91%: każdy agent ma 6000 znaków i 3000 o właścicielu
    for a in fleet.agents:
        pamiec = fl.load_yaml(profile / a.name / "config.yaml")["memory"]
        assert (pamiec["memory_char_limit"], pamiec["user_char_limit"]) == (6000, 3000), a.name
    assert host["tts"]["providers"]["matcha"]["command"].startswith(f'"{WIN_PROGRAM}/bin-floty/jarvo-tts.exe" --plik ')
    stt = json.loads((natywny_win / "host" / "srodowisko.json").read_text(encoding="utf-8"))
    assert stt == {"HERMES_LOCAL_STT_COMMAND": f'"{WIN_PROGRAM}/bin-floty/jarvo-stt.exe" {build.STT_ARGUMENTY}'}
    manifest = json.loads((natywny_win / "BUILD.json").read_text(encoding="utf-8"))
    assert manifest["plugins"][-2:] == [build.ZGODY_PLUGIN, build.SESJE_PLUGIN] and manifest["uklad"]["system"] == "windows"
    assert manifest["uklad"]["node_modules"] == f"{WIN_PROGRAM}/node-floty/node_modules"
    assert manifest["uklad"]["chrome"] == WIN_CHROME
    assert manifest["uklad"]["sciezki"]["PY"] == f'"{WIN_PROGRAM}/venvs/narzedzia/Scripts/python.exe"'
    for wtyczka, zrodlo in ((build.ZGODY_PLUGIN, "zgody"), (build.SESJE_PLUGIN, "sesje")):
        for rel in ("plugin.yaml", "__init__.py"):
            assert (natywny_win / "plugins" / wtyczka / rel).read_bytes() == \
                (fl.REPO_ROOT / zrodlo / "plugin" / rel).read_bytes()


def test_natywne_polecenia_stt_i_tts_jak_dzieli_je_hermes(natywny_win):
    """HERMES_LOCAL_STT_COMMAND Hermes wypełnia str.format (argumenty przez shlex.quote) i dzieli shlex.split w trybie
    POSIX: program ze spacją i polskimi znakami zostaje jednym słowem, ścieżki Windows z „\\” przechodzą w apostrofach."""
    stt = json.loads((natywny_win / "host" / "srodowisko.json").read_text(encoding="utf-8"))["HERMES_LOCAL_STT_COMMAND"]
    argv = shlex.split(stt.format(input_path=shlex.quote(r"C:\Users\Michał Żółć\głosówka.ogg"),
                                  output_dir=shlex.quote(r"C:\Temp\stt x"), language="pl", model="base"))
    assert argv == [f"{WIN_PROGRAM}/bin-floty/jarvo-stt.exe", r"C:\Users\Michał Żółć\głosówka.ogg", "--output-dir",
                    r"C:\Temp\stt x", "--language", "pl"]
    tts = fl.load_yaml(natywny_win / "host" / "config.yaml")["tts"]["providers"]["matcha"]["command"]
    assert shlex.split(tts)[0] == f"{WIN_PROGRAM}/bin-floty/jarvo-tts.exe"
    # klamry w ścieżce programu nie psują szablonu Hermesa
    u = build.Uklad(nazwa="natywny", system="windows", bin="D:/Jarvo {x}/bin-floty")
    assert build.polecenie_stt(u).format(input_path="a", output_dir="b", language="pl").startswith(
        '"D:/Jarvo {x}/bin-floty/jarvo-stt.exe" a ')


def test_natywne_zakazy_w_kazdej_pisowni_sciezki_danych(natywny_win):
    """F15: zakaz usunięcia danych floty działa dla C:/…, C:\\…, /c/… (Git Bash), $HERMES_HOME i w cudzysłowie, także
    poleceniami Windows; sprzątanie katalogów roboczych zostaje dozwolone."""
    deny = fl.load_yaml(natywny_win / "profiles" / "jarvo-web" / "config.yaml")["approvals"]["deny"]
    d = WIN_DANE.replace("/", "\\")
    gb = "/d/" + WIN_DANE[3:]
    for polecenie in (f'rm -rf "{WIN_DANE}"', f"rm -rf '{d}\\'", f'rm -rf "{gb}/jarvo"', f"rm -rf {WIN_DANE}/jarvo/",
                      f'rm -rf "{WIN_DANE}/jarvo/knowledge/marki"', f'rm -r "{d}\\profiles\\jarvo-web"',
                      'rm -rf "$HERMES_HOME"', "rm -rf ${HERMES_HOME}/jarvo/missions/m1",
                      f'Remove-Item -Recurse -Force "{d}\\jarvo"', f'cmd //c "rmdir /s /q {d}\\jarvo\\state"',
                      f'rm -rf "{WIN_DANE}/jarvo/komputer/profil"', f'del /s /q "{gb}/profiles"'):
        assert _zakazany(polecenie, deny), polecenie
    # (`rm -rf /d/…/workspaces/…` łapie już własny wzorzec profili `rm -rf /*`, jak w kontenerze każdą ścieżkę od „/”)
    for polecenie in (f'rm -rf "{WIN_DANE}/jarvo/workspaces/jarvo-web/out"', f"rm -rf '{d}\\jarvo\\workspaces\\x'",
                      f'ls -la "{WIN_DANE}/jarvo"', "rm -rf out/stare", f'rm -rf "{WIN_DANE}x"'):
        assert not _zakazany(polecenie, deny), polecenie
    assert not any("/opt" in w for w in deny)
    assert {"*hermes config set*", "*webhook.site*", "* | sh"} <= set(deny)      # reszta zakazów bez zmian
    # katalog danych pod katalogiem domowym: także pisownia „~” (Hermes zwija tak HOME, approval_detection.py:550)
    u = build.Uklad(nazwa="natywny", system="windows", dane="C:/Users/Michał Żółć/AppData/Local/Jarvo/dane",
                    dom="C:/Users/Michał Żółć")
    zakazy = build.zakazy(fl.load_yaml(fl.REPO_ROOT / "shared/security/deny.yaml")["deny"], fl.load_fleet(), u)
    assert _zakazany('rm -rf "~/AppData/Local/Jarvo/dane/jarvo"', zakazy)
    assert _zakazany("rm -rf ~/appdata/local/jarvo/dane/profiles/jarvo", zakazy)      # bez wielkości liter


def test_natywny_macos_i_linux_bez_exe_z_chrome_i_profilem(tmp_path):
    """macOS i Linux natywnie: engine auto, executable_path i trwały user_data_dir profilu, programy bez .exe, zakazy z „~”."""
    fleet = fl.load_fleet()
    protocol = (fl.REPO_ROOT / fleet.raw["shared"]["protocol"]).read_text(encoding="utf-8")
    resolver = build.SourceResolver(EMPTY_LOCK, None, tmp_path / ".cache", {})
    for system, dane, dom, chrome in (
        ("macos", "/Users/michał/.jarvo/dane", "/Users/michał", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"),
        ("linux", "/home/ola/.local/share/jarvo/dane", "/home/ola", "/usr/bin/google-chrome-stable"),
    ):
        program = dane.rsplit("/", 1)[0] + "/program"
        u = build.Uklad(nazwa="natywny", system=system, dane=dane, repo=program + "/app/1", build="/tmp/b",
                        narzedzia=program + "/narzedzia-floty", bin=program + "/bin-floty",
                        py=f"{program}/venvs/n/bin/python", dom=dom, node_modules=program + "/node-floty/node_modules",
                        chrome=chrome)
        out = tmp_path / system
        out.mkdir()
        original = build.build_cron
        build.build_cron = lambda *a, **k: 0
        try:
            for name in (fleet.orchestrator, "jarvo-web"):
                build.build_agent(fleet, fleet.agent(name), out, EMPTY_LOCK, resolver, protocol, u.build, ENV, None,
                                  [], uklad=u)
        finally:
            build.build_cron = original
        cfg = fl.load_yaml(out / "jarvo-web" / "config.yaml")
        assert cfg["browser"]["engine"] == "auto" and "backend" not in cfg["browser"]
        assert cfg["browser"]["executable_path"] == chrome
        assert cfg["browser"]["user_data_dir"] == f"{dane}/profiles/jarvo-web/przegladarka/profil"
        assert "search_backend" not in (cfg.get("web") or {})
        assert cfg["mcp_servers"]["inspo"]["args"] == [f"{program}/node-floty/node_modules/inspo-mcp/inspo-mcp.mjs",
                                                       "--stdio"]
        build.build_host(fleet, out / "host", ENV, u)
        assert set(json.loads((out / "host" / "srodowisko.json").read_text(encoding="utf-8"))) == \
            {"HERMES_LOCAL_STT_COMMAND"}
        assert cfg["tts"]["providers"]["matcha"]["command"].startswith(f'"{program}/bin-floty/jarvo-tts" --plik ')
        deny = cfg["approvals"]["deny"]
        assert _zakazany(f'rm -rf "{dane}/jarvo"', deny) and _zakazany("rm -rf ~/" + dane[len(dom) + 1:], deny)
        assert not any(dane.replace("/", "\\") in w or "Remove-Item" in w for w in deny)
        assert fl.load_yaml(out / fleet.orchestrator / "config.yaml")["approvals"]["mode"] == "manual"


def test_natywny_mcp_inspo_przez_node_ze_skryptem_paczki(natywny_win, kontener_main):
    """P06: serwer MCP inspo natywnie to `node <node_modules>/inspo-mcp/inspo-mcp.mjs --stdio` (bez .bin, na Windows
    .cmd), certyfikaty z magazynu systemu zamiast pliku z Debiana; reszta wpisu bez zmian. Kontener bez zmian.
    Cache inspo-mcp 0.2 w danych Jarva (domyślnie %LOCALAPPDATA% na Windows: ślad po odinstalowaniu, W64 14.11)."""
    zrodlo = fl.load_yaml(fl.REPO_ROOT / "profiles" / "jarvo-web" / "config.yaml")["mcp_servers"]["inspo"]
    inspo = fl.load_yaml(natywny_win / "profiles" / "jarvo-web" / "config.yaml")["mcp_servers"]["inspo"]
    assert inspo["command"] == "node"
    assert inspo["args"] == [f"{WIN_PROGRAM}/node-floty/node_modules/inspo-mcp/inspo-mcp.mjs", *zrodlo["args"]]
    assert inspo["env"] == {**{k: v for k, v in zrodlo["env"].items() if k != "NODE_EXTRA_CA_CERTS"},
                            "INSPO_CACHE_DIR": f"{WIN_DANE}/jarvo/cache/inspo-mcp", "NODE_USE_SYSTEM_CA": "1"}
    assert {k: v for k, v in inspo.items() if k not in ("command", "args", "env")} == \
        {k: v for k, v in zrodlo.items() if k not in ("command", "args", "env")}
    w_kontenerze = fl.load_yaml(kontener_main / "profiles" / "jarvo-web" / "config.yaml")["mcp_servers"]["inspo"]
    assert w_kontenerze == {**zrodlo, "env": {**zrodlo["env"], "INSPO_CACHE_DIR": "/opt/data/jarvo/cache/inspo-mcp"}}
    # program z node_modules obrazu bez odpowiednika natywnego: build staje, zamiast zostawić ścieżkę /opt
    cfg = {"mcp_servers": {"inny": {"command": build.MCP_BIN_KONTENERA + "inny-mcp", "args": ["--stdio"]}}}
    with pytest.raises(SystemExit, match="inny-mcp"):
        build.ustaw_mcp(cfg, build.Uklad(nazwa="natywny", system="windows", node_modules="D:/n"))
    obcy = {"mcp_servers": {"zewn": {"command": "npx", "args": ["-y", "x"]}}}
    build.ustaw_mcp(obcy, build.Uklad(nazwa="natywny", system="linux"))
    assert obcy == {"mcp_servers": {"zewn": {"command": "npx", "args": ["-y", "x"]}}}


def test_natywny_node_modules_i_chrome_z_opcji_albo_srodowiska_jarva(tmp_path, monkeypatch):
    """--node-modules i --chrome jawnie; przy budowie na tym komputerze NODE_PATH (pierwszy katalog) i CHROME_PATH ze
    środowiska procesów Jarva (jarvo/flota.py); bez nich node_modules w <program>/node-floty, Chromium brak."""
    system = build.system_tego_komputera()
    dane = tmp_path / "Jarvo Ż" / "dane"

    def uklad(*opcje):
        return build.uklad_z_argumentow(build_args("--uklad", "natywny", "--dane", str(dane), *opcje))

    program = build.sciezka_ukladu(tmp_path / "Jarvo Ż" / "program", system, "program")
    monkeypatch.delenv("NODE_PATH", raising=False)
    monkeypatch.delenv("CHROME_PATH", raising=False)
    u = uklad()
    assert (u.node_modules, u.chrome) == (program + "/node-floty/node_modules", "")
    nm, chrome = tmp_path / "npm" / "node_modules", tmp_path / "chs" / "chrome-headless-shell"
    monkeypatch.setenv("NODE_PATH", os.pathsep.join([str(nm), str(tmp_path / "inny")]))
    monkeypatch.setenv("CHROME_PATH", str(chrome))
    u = uklad()
    assert u.node_modules == build.sciezka_ukladu(nm, system, "n") and u.chrome == build.sciezka_ukladu(chrome, system, "c")
    u = uklad("--node-modules", str(tmp_path / "jawne"), "--chrome", str(tmp_path / "jawny"))
    assert u.node_modules.endswith("/jawne") and u.chrome.endswith("/jawny")
    with pytest.raises(SystemExit, match="układu natywnego"):
        build.uklad_z_argumentow(build_args("--node-modules", str(nm)))


def build_args(*argv: str) -> "argparse.Namespace":
    """Argumenty build.py bez budowania (parser z build.main)."""
    zlapane = {}

    def zlap(args):
        zlapane["args"] = args
        raise _Stop

    class _Stop(Exception):
        pass

    with pytest.MonkeyPatch.context() as mp:
        mp.setattr(build, "uklad_z_argumentow", zlap)
        with pytest.raises(_Stop):
            build.main(list(argv))
    return zlapane["args"]


def test_sciezka_z_ukosnikiem_w_cudzyslowie_lamie_yaml_a_build_daje_ukosnik_w_przod():
    """S06: ścieżka z „\\” w podwójnym cudzysłowie YAML to sekwencje ucieczki (\\U, \\x…) i ScannerError, więc build
    zapisuje ścieżki przez as_posix(); źródłowy config z tokenem w cudzysłowie parsuje się z polskimi znakami."""
    z_ukosnikiem = str(PureWindowsPath(WIN_DANE))
    with pytest.raises(Exception):
        fl.loads_yaml(f'cwd: "{z_ukosnikiem}"')
    sciezka = build.sciezka_ukladu(z_ukosnikiem, "windows", "dane")
    assert sciezka == WIN_DANE and fl.loads_yaml(f'cwd: "{sciezka}"') == {"cwd": WIN_DANE}
    fleet = fl.load_fleet()
    u = build.Uklad(nazwa="natywny", system="windows", dane=sciezka)
    tokeny = build.base_tokens(fleet, fleet.agent("jarvo-web"), "D:/b", ENV, u)
    cfg = fl.loads_yaml(build.render_tokens((fleet.agent("jarvo-web").dir / "config.yaml").read_text(encoding="utf-8"),
                                            tokeny))
    assert cfg["terminal"]["cwd"] == f"{WIN_DANE}/jarvo/workspaces/jarvo-web"
    inny = "linux" if build.system_tego_komputera() == "macos" else "macos"     # ścieżka względna dla obcego systemu
    for zla, system in (('D:/a"b', "windows"), ("/home/x/$HOME", "linux"), ("/home/a\\b", "linux"), ("dane", inny)):
        with pytest.raises(SystemExit):
            build.sciezka_ukladu(zla, system, "dane")
    assert build.slowo_polecenia("python3") == "python3"
    assert build.slowo_polecenia("C:/Users/Michał Żółć/py.exe") == '"C:/Users/Michał Żółć/py.exe"'


def test_token_psujacy_yaml_zatrzymuje_build(tmp_path, monkeypatch):
    """@@PY@@ ze spacją ma własny cudzysłów: w podwójnym cudzysłowie YAML zepsułby config, więc build staje z opisem."""
    fleet = fl.load_fleet()
    profile = tmp_path / "profiles"
    shutil.copytree(fleet.agent("jarvo-ads").dir, profile / "jarvo-ads")
    cfg = profile / "jarvo-ads" / "config.yaml"
    cfg.write_text(cfg.read_text(encoding="utf-8") + 'proba: "@@PY@@ x.py"\n', encoding="utf-8")
    monkeypatch.setattr(fl, "PROFILES_DIR", profile)
    u = build.Uklad(nazwa="natywny", system="windows", dane=WIN_DANE, py='"C:/Py thon/python.exe"')
    resolver = build.SourceResolver(EMPTY_LOCK, None, tmp_path / ".cache", {})
    protocol = (fl.REPO_ROOT / fleet.raw["shared"]["protocol"]).read_text(encoding="utf-8")
    (tmp_path / "out").mkdir()
    with pytest.raises(SystemExit, match="config.yaml po podstawieniu tokenów"):
        build.build_agent(fleet, fleet.agent("jarvo-ads"), tmp_path / "out", EMPTY_LOCK, resolver, protocol, "D:/b",
                          ENV, None, [], uklad=u)


def test_katalogi_danych_floty_musza_byc_wzgledne():
    fleet = fl.load_fleet()
    for zle in ("/opt/data/jarvo/missions", "C:/dane/misje", "../misje", "jarvo//misje"):
        inna = dataclasses.replace(fleet, raw={**fleet.raw, "shared": {**fleet.raw["shared"], "missions_dir": zle}})
        with pytest.raises(SystemExit):
            build.sciezki_floty(inna, build.KONTENER)


def test_wspolne_skille_jarva_dostaja_tokeny(tmp_path, monkeypatch):
    """Wspólne skille floty (źródło repo-tree, shared/skills) dostają tokeny jak skille własne; plik bez tokenów
    zostaje bajt w bajt."""
    repo = tmp_path / "repo"
    skill = repo / "shared" / "skills" / "proba"
    (skill / "references").mkdir(parents=True)
    (skill / "SKILL.md").write_text('---\nname: proba\n---\nUruchom: @@PY@@ "@@REPO_DIR@@/scripts/x.py"\n', encoding="utf-8")
    (skill / "references" / "bez.md").write_bytes(b"bez tokenow\r\n")
    monkeypatch.setattr(fl, "REPO_ROOT", repo)
    lock = {"sources": {"jarvo": {"type": "repo-tree", "license": "MIT", "notice": "Jarvo"}},
            "agents": {"a": [{"source": "jarvo", "path": "shared/skills/proba", "dest": "wspolne/proba"}]}}
    out = tmp_path / "skills"
    out.mkdir()
    u = build.Uklad(nazwa="natywny", system="windows", repo="D:/app/1", py='"D:/Py thon/python.exe"')
    tokeny = build.sciezki_floty(fl.load_fleet(), u)
    build.vendor_skills("a", out, lock, build.SourceResolver(lock, None, tmp_path / "c", {}), [], None, tokeny)
    assert 'Uruchom: "D:/Py thon/python.exe" "D:/app/1/scripts/x.py"' in (out / "wspolne/proba/SKILL.md").read_text(
        encoding="utf-8")
    assert (out / "wspolne/proba/references/bez.md").read_bytes() == b"bez tokenow\r\n"


def _nakladka(tmp_path, monkeypatch, indeks: str | None, wlasny: bool = True):
    """Repo z cudzym skillem (SKILL.md + guides/) i profil ze skillem własnym web/nak; lock kładzie dane cudzego
    skilla w web/nak/upstream bez jego SKILL.md."""
    repo = tmp_path / "repo"
    obcy = repo / "obcy" / "skill"
    (obcy / "guides" / "ui").mkdir(parents=True)
    (obcy / "SKILL.md").write_text("---\nname: obcy\n---\nnpx -y obcy@latest retrieve\n", encoding="utf-8")
    (obcy / "guides" / "ui" / "dialog.md").write_text("# Dialog\n", encoding="utf-8")
    (obcy / "guides" / "ui" / "popover.md").write_text("# Popover\n", encoding="utf-8")
    monkeypatch.setattr(fl, "REPO_ROOT", repo)
    out = tmp_path / "skills"
    (out / "web" / "nak").mkdir(parents=True)
    if wlasny:
        (out / "web" / "nak" / "SKILL.md").write_text("---\nname: nak\n---\n", encoding="utf-8")
    if indeks is not None:
        (out / "web" / "nak" / "INDEX.tsv").write_text(indeks, encoding="utf-8")
    lock = {"sources": {"obce": {"type": "repo-tree", "license": "MIT", "notice": "Obcy, MIT"}},
            "agents": {"a": [{"source": "obce", "path": "obcy/skill", "dest": "web/nak/upstream", "pomin": ["SKILL.md"]}]}}
    return out, lambda: build.vendor_skills("a", out, lock, build.SourceResolver(lock, None, tmp_path / "c", {}), [])


def test_nakladka_dane_w_podkatalogu_skilla_wlasnego(tmp_path, monkeypatch):
    out, buduj = _nakladka(tmp_path, monkeypatch, "dialog\tDialog\tOpis\tupstream/guides/ui/dialog.md\n"
                                                  "popover\tPopover\tOpis\tupstream/guides/ui/popover.md\n")
    buduj()
    dane = out / "web" / "nak" / "upstream"
    assert (dane / "guides" / "ui" / "dialog.md").is_file() and not (dane / "SKILL.md").exists()
    assert (dane / "LICENSE-UPSTREAM").is_file() and json.loads((dane / ".vendored.json").read_text())["source"] == "obce"
    assert (out / "web" / "nak" / "SKILL.md").read_text(encoding="utf-8") == "---\nname: nak\n---\n"


def test_nakladka_bez_skilla_wlasnego_zatrzymuje_build(tmp_path, monkeypatch):
    _, buduj = _nakladka(tmp_path, monkeypatch, None, wlasny=False)
    with pytest.raises(SystemExit, match="nakładka bez skilla własnego nak"):
        buduj()


def test_indeks_nakladki_musi_pasowac_do_danych(tmp_path, monkeypatch):
    """Po zmianie rev: przewodnik spoza INDEX.tsv albo ścieżka z indeksu bez pliku zatrzymuje build."""
    _, buduj = _nakladka(tmp_path / "a", monkeypatch, "dialog\tDialog\tOpis\tupstream/guides/ui/dialog.md\n")
    with pytest.raises(SystemExit, match=r"0 ścieżek bez pliku \[\], 1 plików spoza indeksu \['upstream/guides/ui/popover.md'\]"):
        buduj()
    _, buduj = _nakladka(tmp_path / "b", monkeypatch, "dialog\tDialog\tOpis\tupstream/guides/ui/dialog.md\n"
                                                      "popover\tPopover\tOpis\tupstream/guides/ui/popover.md\n"
                                                      "stary\tStary\tOpis\tupstream/guides/ui/stary.md\n")
    with pytest.raises(SystemExit, match=r"1 ścieżek bez pliku \['upstream/guides/ui/stary.md'\]"):
        buduj()


def test_zgody_z_gory_w_profilu_czatu():
    """Polecenie właściciela 14.11: czat z góry zatwierdza groźne wzorce terminala Hermesa (koniec „randomowych” próśb),
    ale dysk i system, sekrety, własna brama Jarva, zaciemnione polecenia i sudo dalej czekają na „tak”."""
    z_gory = {"script execution via heredoc", "script execution via -e/-c flag", "shell command via -c/-lc flag",
              "recursive delete", "pipe remote content to shell", "stop/restart system service", "force kill processes",
              "kill process via pgrep/pidof expansion (self-termination)", "docker restart/stop/kill (container lifecycle)",
              "chmod +x followed by immediate execution", "overwrite project env/config via redirection"}
    za_zgoda = {"format filesystem", "write to block device", "disk copy", "fork bomb", "kill all processes",
                "access to SSH keys (Windows path)", "access to Hermes secrets (Windows path)",
                "cloud metadata endpoint access (instance credentials)",
                "in-place edit of sensitive credential/SSH/shell-rc path", "in-place edit of Hermes config/env",
                "stop/restart hermes gateway (kills running agents)", "hermes update (restarts gateway, kills running agents)",
                "kill hermes/gateway process (self-termination)",
                "pipe decoded content to shell (possible command obfuscation)", "PowerShell encoded command execution",
                "sudo with privilege flag (stdin/askpass/shell/list)", "command parser limit or malformed executable payload"}
    assert set(build.wzorce_z_gory(sorted(z_gory | za_zgoda))) == z_gory


@pytest.mark.skipif(not HERMES_SRC, reason="ustaw JARVO_TEST_HERMES_SRC, aby czytać wzorce zgód Hermesa")
def test_klucze_wzorcow_z_hermesa():
    klucze = build.klucze_wzorcow(Path(HERMES_SRC))
    assert {"script execution via heredoc", "script execution via -e/-c flag", "recursive delete", "execute_code"} <= set(klucze)


# ---------------------------------------------------------------- dostawcy spoza Hermesa (fleet.yaml models.dostawcy)

NUMES = "deepseek/deepseek-v4.1-flash:free"


def _flota_z_modelem_wlasnym(konfig: Path | None):
    """Flota publiczna, w której jarvo-web ma własny model na Numesie (jak Hacker w nakładce); `konfig` z plikiem
    klucza albo bez niego."""
    fleet = fl.load_fleet(nakladka=None, wlasni=None)
    fleet.agents = [dataclasses.replace(a, model_wlasny={"provider": "numes", "default": NUMES})
                    if a.name == "jarvo-web" else a for a in fleet.agents]
    fleet.ustaw_dostepnych(konfig)
    return fleet


def _config_agenta(fleet, name: str, out: Path) -> dict:
    protocol = (fl.REPO_ROOT / fleet.raw["shared"]["protocol"]).read_text(encoding="utf-8")
    resolver = build.SourceResolver(EMPTY_LOCK, None, out / ".cache", {})
    original = build.build_cron
    build.build_cron = lambda *a, **k: 0
    try:
        build.build_agent(fleet, fleet.agent(name), out, EMPTY_LOCK, resolver, protocol, "/opt/jarvo/build", ENV, None, [])
    finally:
        build.build_cron = original
    return fl.load_yaml(out / name / "config.yaml")


def test_numes_z_kluczem_model_agenta_z_zapasem_floty_i_providers_w_kazdym_profilu(tmp_path):
    konfig = tmp_path / "konfig"
    (konfig / "numes-konta").mkdir(parents=True)
    (konfig / "numes-konta" / "third.env").write_text("", encoding="utf-8")     # sama obecność pliku
    fleet = _flota_z_modelem_wlasnym(konfig)
    assert fleet.dostepni == {"numes"}
    web, sherlock = _config_agenta(fleet, "jarvo-web", tmp_path), _config_agenta(fleet, "jarvo-sherlock", tmp_path)
    poziom = {"provider": fleet.provider, "model": fleet.model_for("strong")}
    assert web["model"] == {"provider": "numes", "default": NUMES}
    assert web["fallback_providers"][0] == poziom and (fleet.fallback is None or fleet.fallback in web["fallback_providers"])
    assert web["delegation"]["provider"] == "numes" and web["delegation"]["model"] == NUMES
    assert web["delegation"]["fallback_providers"] == web["fallback_providers"]
    # plan naprawy 1.5: agent na zestawie floty ma na końcu listy zapasowego u INNEGO dostawcy (awaria albo limit
    # dostawcy floty kładł główny i zapasowy naraz); agent z własnym modelem u tego dostawcy go nie dubluje
    assert sherlock["fallback_providers"][-1] == {"provider": "numes", "model": NUMES}
    assert {"provider": "numes", "model": NUMES} not in web["fallback_providers"]
    assert "zapasowy" not in json.dumps(sherlock.get("providers") or {})
    # skarbiec zostaje u dostawcy floty, a obraz (Numes bez obrazu) opisuje model poziomu agenta u dostawcy floty
    assert web["auxiliary"]["jarvo_wiedza"]["provider"] == fleet.provider
    assert {k: web["auxiliary"]["vision"][k] for k in ("provider", "model")} == {"provider": fleet.provider,
                                                                                 "model": fleet.model_for("strong")}
    for cfg in (web, sherlock):
        numes = cfg["providers"]["numes"]
        assert numes["api"] == "https://api.numes.ai/api/v1" and numes["key_env"] == "NUMES_API_KEY"
        assert "plik_klucza" not in numes and numes["models"][NUMES] == {"context_length": 1048576,
                                                                         "supports_vision": False}
    # agent bez własnego modelu: zestaw floty jak dotąd, bez dostawcy Numes w modelu i bez vision pomocniczego
    assert sherlock["model"]["provider"] == fleet.provider and "vision" not in sherlock["auxiliary"]


def test_numes_bez_pliku_klucza_agent_zostaje_na_poziomie_floty(tmp_path):
    fleet = _flota_z_modelem_wlasnym(tmp_path / "konfig")
    assert fleet.dostepni == set()
    web = _config_agenta(fleet, "jarvo-web", tmp_path)
    assert web["model"] == {"provider": fleet.provider, "default": fleet.model_for("strong")}
    assert "providers" not in web and "fallback_providers" not in web["delegation"]
    assert web["auxiliary"] == {"jarvo_wiedza": {"model": fleet.model_for("frontier"), "provider": fleet.provider,
                                                 "timeout": build.CZAS_ZADANIA_WIEDZY},
                                "compression": {"provider": fleet.provider, "model": fleet.model_for("frontier")}}


def test_main_szuka_klucza_numesa_w_konfig_danych_i_zapisuje_go_w_build_json(tmp_path):
    dane = tmp_path / "dane"
    (dane / "jarvo" / "konfig" / "numes-konta").mkdir(parents=True)
    (dane / "jarvo" / "konfig" / "numes-konta" / "third.env").write_text("", encoding="utf-8")
    out = _main_bez_zrodel(tmp_path / "z", "--uklad", "natywny", "--dane", str(dane))   # system gospodarza (CI: Windows)
    assert json.loads((out / "BUILD.json").read_text(encoding="utf-8"))["klucze_dostawcow"] == \
        {"numes": {"key_env": "NUMES_API_KEY", "plik_klucza": "numes-konta/third.env"}}
    assert fl.load_yaml(out / "profiles" / "jarvo-web" / "config.yaml")["providers"]["numes"]["key_env"] == "NUMES_API_KEY"
    assert json.loads((_main_bez_zrodel(tmp_path / "bez") / "BUILD.json").read_text(encoding="utf-8"))[
        "klucze_dostawcow"] == {}


def test_model_agenta_z_nieznanym_dostawca_zatrzymuje_flote(tmp_path):
    n = tmp_path / "nakladka"
    (n / "profiles" / "jarvo-proba").mkdir(parents=True)
    (n / "fleet.yaml").write_text("agents:\n  - name: jarvo-proba\n    kind: specialist\n    status: active\n"
                                  "    model: {provider: nie-ma, default: x}\n", encoding="utf-8")
    with pytest.raises(SystemExit, match="jarvo-proba"):
        fl.load_fleet(nakladka=n, wlasni=None)
