// Powtórzenie nie może zaliczyć poprzedniej rozmowy ani nadpisać czerwonego kroku samym ok: true.
import { readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

const wymagania = new Map([
  ['Zimne wejście', 2000], ['Powrót', 1000], ['Jarvo', 500], ['Wysiłek myślenia', 300], ['Model w rozmowie', 300],
  ['Inny agent', 500], ['Powrót do Jarva', 500], ['Starsze wiadomości'], ['Rozmowa próbna', 500], ['Pisanie'],
  ['Załącznik'], ['Zdjęcie załącznika'], ['Wybór modelu', 300], ['Zamknięcie wyboru', 300], ['Pierwszy znak życia', 1500],
  ['Odpowiedź'], ['Stan po odpowiedzi'], ['Oś floty'], ['Przewijanie: Oś floty'], ['Zadania dnia'],
  ['Przewijanie: Zadania dnia'], ['Treść zadania'], ['Aktualizacje'], ['Przewijanie: Aktualizacje'], ['Mózg'],
  ['Przewijanie: Mózg'], ['Ustawienia'], ['Przewijanie: Ustawienia'], ['Użycie', 300], ['Powrót do Użycia', 300],
]);
const czas = n => Number.isFinite(n) && n >= 0;

export function wymagaMysli(lokalny, model) {
  return lokalny || (!['off', 'none'].includes(model?.wysilek)
    && !!(model?.myslenie || model?.wysilek || /deepseek[/-](r1|v4)|gpt-[56]|^o[134]/i.test(model?.model)));
}

// Ten sam warunek podczas gestu i przy odbiorze zapisanych wyników. Ostatni ruch może
// dojść do początku krótszej historii, ale do oceny potrzeba trzech pełnych przesunięć.
export function bladHistorii({ machniecia: seria, powrot: dol }, jezyk) {
  const pl = jezyk === 'pl';
  if (!Array.isArray(seria) || !Array.isArray(dol) || dol.length !== 3 || seria.length > 6
      || [...seria, ...dol].some(r => !czas(r?.droga) || !Number.isInteger(r.klatki) || r.klatki < 0)
      || seria.some((r, i) => typeof r.poczatek !== 'boolean' || r.rozpedzony !== (i === 5) || (r.poczatek && i !== seria.length - 1))) {
    return pl ? 'Niepełny pomiar gestów' : 'Incomplete scrolling measurements';
  }
  const pelne = seria.filter(r => !r.poczatek);
  if (pelne.length < 3) return pl ? 'Za krótka historia' : 'History too short';
  const mediana = pole => dol.map(r => r[pole]).sort((a, b) => a - b)[1];
  const droga = mediana('droga'), klatki = mediana('klatki');
  // Przy CPU 4× wolniejszym liczba klatek się waha. Droga ujawnia urwany rozpęd,
  // klatki odróżniają postój od płynnego dojścia do tej samej pozycji.
  if (!droga || !klatki || pelne.some(r => r.droga < .8 * droga || (!r.rozpedzony && r.klatki < .6 * klatki))) {
    return pl ? 'Przerwany ruch do starszych wiadomości' : 'Interrupted scroll towards older messages';
  }
  return '';
}

export function sprawdz(wynik, rozmowy = new Set()) {
  const bledy = [];
  const profile = new Set(['390/pl', '390/en', '1366/pl', '1366/en']);
  if (!['atrapa', 'chmura'].includes(wynik.dostawca)) bledy.push('dostawca');
  for (const p of wynik.profile) {
    const klucz = `${p.szerokosc}/${p.jezyk}`;
    const blad = co => bledy.push(`${klucz}: ${co}`);
    if (!Number.isInteger(p.szerokosc) || typeof p.jezyk !== 'string' || !profile.delete(klucz)) blad('profil');
    if (p.ok !== true || p.blad || p.bladBramki || p.bladSprzatania) blad('przebieg');
    const brak = new Map(wymagania);
    const gest = p.jezyk === 'pl' ? 'Machnięcia do starszych wiadomości' : 'Flicks towards older messages';
    if (p.szerokosc === 390) brak.set(gest, null);
    for (const k of p.kroki) {
      const limit = brak.get(k.nazwa);
      // Przy zmianie ekranu przeglądarka odwołuje potwierdzenia, których bramka próby nie wysyła dalej.
      if (!Array.isArray(k.siec) || k.siec.some(s => !/^POST \/api\/plugins\/jarvo-hq\/[^ ]+\/(przeczytane|reakcja|subskrypcje) net::ERR_ABORTED$/.test(s))) blad(`${k.nazwa}: HTTP`);
      if (!brak.delete(k.nazwa) || k.ok !== true || k.blad || k.konsola?.length !== 0 || !czas(k.ms)
          || (limit && (k.prog !== limit || k.ms > limit))) blad(k.nazwa);
      if (['Wysiłek myślenia', 'Model w rozmowie', 'Wybór modelu'].includes(k.nazwa)
          && (k.ladowanie !== false || k.pusty !== false)) blad(`${k.nazwa}: lista`);
      if (k.nazwa === 'Stan po odpowiedzi' && (k.serwer?.aktywne !== 0 || k.watekPracuje !== false
          || k.widok !== (p.jezyk === 'pl' ? 'wolny' : 'idle'))) blad('stan po odpowiedzi');
      if (['Zimne wejście', 'Powrót'].includes(k.nazwa) && (k.px !== p.szerokosc || !czas(k.tresc) || k.tresc > k.ms
          || (p.szerokosc === 390 && !(k.dotyk > 0)))) blad('ekran');
      if (k.nazwa === gest) {
        const problem = bladHistorii(k, p.jezyk);
        if (problem) blad(problem);
      }
      if (k.nazwa === 'Pierwszy znak życia' && k.ms !== p.odp?.zycie) blad('czas pierwszego sygnału');
      if (k.nazwa === 'Odpowiedź' && k.ms !== p.odp?.koniec) blad('czas odpowiedzi');
    }
    for (const nazwa of brak.keys()) blad(nazwa);
    const r = p.rozmowa, o = p.odp, m = p.model;
    if (!/^wp_[0-9a-f]{21}$/.test(r?.id) || rozmowy.has(r.id) || ![200, 201, 202].includes(r.post)
        || ![200, 204].includes(r.delete) || r.po !== 404 || r.usunieta !== true) blad('rozmowa próbna');
    else rozmowy.add(r.id);
    const lokalny = wynik.dostawca === 'atrapa';
    if (lokalny ? m?.model !== 'atrapa' || m.grupa !== 'custom' || m.rodzaj !== 'wlasny'
      : !m?.model || m.model === 'atrapa' || /^custom(:|$)/i.test(m.grupa) || !['subskrypcja', 'klucz'].includes(m.rodzaj)) blad('model');
    if (o?.poprawna !== true || o.blad || !czas(o.zycie) || !czas(o.koniec) || o.zycie > o.koniec
        || o.wymagana !== wymagaMysli(lokalny, m)
        || (o.wymagana && (!czas(o.mysl) || o.mysl < o.zycie || o.mysl > o.koniec))) blad('odpowiedź');
  }
  for (const klucz of profile) bledy.push(`${klucz}: brak profilu`);
  return bledy;
}

export function odbierz(sha, wyniki) {
  if (!/^[0-9a-f]{40}$/.test(sha) || wyniki.length < 2) throw Error('Potrzebne są pełny identyfikator kodu i co najmniej dwie próby. Full commit and two runs required.');
  const rozmowy = new Set(), bledy = [];
  for (const [i, wynik] of wyniki.entries()) {
    if (wynik.zakonczono !== true || wynik.bledy?.length !== 0 || wynik.sha !== sha || wynik.dostawca !== wyniki[0].dostawca) {
      bledy.push(`${i + 1}: nieukończona próba, błąd, wersja lub dostawca`);
    }
    for (const blad of sprawdz(wynik, rozmowy)) bledy.push(`${i + 1}: ${blad}`);
  }
  return { sha, dostawca: wyniki[0].dostawca, proby: wyniki.length, rozmowy: rozmowy.size, kroki_czerwone: bledy, ok: !bledy.length };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const wynik = odbierz(process.argv[2], process.argv.slice(3).map(plik => JSON.parse(readFileSync(plik, 'utf8'))));
  console.log(JSON.stringify(wynik));
  if (!wynik.ok) process.exitCode = 1;
}
