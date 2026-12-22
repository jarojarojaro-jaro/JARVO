"""Trasy wtyczki jarvo-wiedza (Mózg) na sztucznym skarbcu i pamięci Hermesa."""
from __future__ import annotations

import json
import os

P = '/api/plugins/jarvo-wiedza'

NOTATKA_AUDYT = """---
typ: pojecie
tagi: [web]
utworzono: 2026-11-01
zmieniono: 2026-11-01
status: aktualna
zrodlo: karta t_1
---
# Audyt strony

**Audyt strony to Lighthouse, axe i linkinator.**

Szczegóły w [[agenci/jarvo-web/_hub-web|Web]].

## Powiązane
- hub: [[pojecia/_hub-pojecia]]
- [[nie/ma]]
"""

HUB_WEB = """---
typ: hub
tagi: [web]
utworzono: 2026-11-01
zmieniono: 2026-11-01
status: aktualna
zrodlo: zasiew
---
# Web (jarvo-web)

## Notatki
- [[pojecia/audyt strony]]
"""

HUB_POJECIA = """---
typ: hub
tagi: []
utworzono: 2026-11-01
zmieniono: 2026-11-01
status: aktualna
zrodlo: zasiew
---
# Pojęcia

- [[pojecia/audyt strony]]
"""


def _plik(p, tekst, ts=1795852800):
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(tekst, encoding='utf-8')
    os.utime(p, (ts, ts))


def przygotuj(home):
    skarbiec = home / 'jarvo/knowledge'
    _plik(skarbiec / 'pojecia/audyt strony.md', NOTATKA_AUDYT)
    _plik(skarbiec / 'agenci/jarvo-web/_hub-web.md', HUB_WEB)
    _plik(skarbiec / 'pojecia/_hub-pojecia.md', HUB_POJECIA)
    _plik(skarbiec / 'LOG.md', '# Log skarbca\n')
    state = home / 'jarvo/state'
    state.mkdir(parents=True, exist_ok=True)
    (state / 'wiedza-agenci.json').write_text(json.dumps({
        'jarvo-web': {'hub': 'agenci/jarvo-web/_hub-web', 'short': 'Web', 'marka': ''},
        'jarvo-ads': {'hub': 'agenci/jarvo-ads/_hub-ads', 'short': 'Ads', 'marka': ''},
    }, ensure_ascii=False), encoding='utf-8')
    for profil, memory, user in (
        ('jarvo', 'Patrol co 30 minut\n§\nBrief o 07:50', 'JARO pisze krótko'),
        ('jarvo-web', 'Hosting enigmy: SEOHost (22.11)', ''),
    ):
        katalog = home / 'profiles' / profil
        _plik(katalog / 'memories/MEMORY.md', memory)
        _plik(katalog / 'memories/USER.md', user)


def seria(c, p=P):
    r = c.get(p + '/graph')
    assert r.status_code == 200 and 'wezly' in r.json(), r.text
    r = c.get(p + '/note', params={'path': 'pojecia/audyt strony'})
    assert r.status_code == 200 and r.json()['tytul'] == 'Audyt strony', r.text
    c.get(p + '/note', params={'path': '../../etc/passwd'})
    c.get(p + '/note', params={'path': 'pojecia/nie ma'})
    c.get(p + '/note')
    c.get(p + '/note', params={'path': ''})
    for q in ('lighthouse axe', 'lighthouse', 'audyt', '', 'Łódź', 'x' * 400):
        c.get(p + '/search', params={'q': q})
    c.get(p + '/search', params={'q': 'lighthouse', 'folder': 'agenci'})
    for limit in ('1', '0', '-1', '1.0', '1_0', '999999999999999999999999999999', 'zle', '9' * 4301):
        c.get(p + '/search', params={'q': 'lighthouse', 'limit': limit})
    c.get(p + '/search')
    g = c.get(p + '/pamiec')
    assert g.status_code == 200 and set(g.json()) == {'memory', 'user'}, g.text
    gweb = c.get(p + '/pamiec', params={'profil': 'jarvo-web'})
    assert gweb.status_code == 200, gweb.text
    for profil in ('jarvo-obcy', '../jarvo', 'jarvo-web/../jarvo', 'jarvo-ads', 'JARVO-WEB'):
        c.get(p + '/pamiec', params={'profil': profil})
    # uwaga do notatki: szkic w skrzynka/, odmowy przed zapisem
    c.post(p + '/remark', json={'path': 'pojecia/audyt strony', 'uwaga': 'za'})
    c.post(p + '/remark', json={'path': 'pojecia/nie ma', 'uwaga': 'Brakuje notatki.'})
    c.post(p + '/remark', json={'path': 'pojecia/audyt strony', 'uwaga': 'Brakuje informacji o Lighthouse CI.'})
    c.post(p + '/remark', json={'path': 'pojecia/audyt strony', 'uwaga': 'Dobra uwaga.'},
           headers={'Sec-Fetch-Site': 'cross-site'})
    # pamięć: odmowy i zapis
    c.put(p + '/pamiec/user', json={'wpisy': ['JARO'], 'wersja': 'zla'})
    c.put(p + '/pamiec/user', json={'wpisy': ['a' * 2500], 'wersja': g.json()['user']['wersja']})
    c.put(p + '/pamiec/user', content='zle', headers={'Content-Type': 'application/json'})
    c.put(p + '/pamiec/user', json=[], headers={'X-Jarvo-Request': '1'})
    c.put(p + '/pamiec/sekrety', json={'wpisy': ['x'], 'wersja': ''})
    c.put(p + '/pamiec/user', json={'wpisy': ['x'], 'wersja': g.json()['user']['wersja']},
          headers={'Sec-Fetch-Site': 'cross-site'})
    c.put(p + '/pamiec/user', json={'wpisy': ['JARO pisze krótko', 'Nowy wpis z Mózgu'],
                                    'wersja': g.json()['user']['wersja']})
    c.put(p + '/pamiec/user?profil=jarvo-web',
          json={'wpisy': ['JARO chce Astro na stronach'], 'wersja': gweb.json()['user']['wersja']})
    c.put(p + '/pamiec/memory?profil=jarvo-web',
          json={'wpisy': ['Hosting: SEOHost'], 'wersja': gweb.json()['memory']['wersja']})
    c.put(p + '/pamiec/user?profil=jarvo-web',
          json={'wpisy': ['x'], 'wersja': gweb.json()['user']['wersja']},
          headers={'Sec-Fetch-Site': 'cross-site'})
    c.get(p + '/pamiec')
    c.get(p + '/pamiec', params={'profil': 'jarvo-web'})
    c.get(p + '/note', params={'path': 'pamiec jarva'})
    c.get(p + '/graph')
