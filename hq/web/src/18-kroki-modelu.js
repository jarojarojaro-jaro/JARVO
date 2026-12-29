// Kroki instalacji modelu na tym komputerze: jedna lista dla Ustawień (33-model-lokalny.js) i pierwszego spotkania
// (37-poznajmy.js). Instalator podaje krok w polu `etap` (jarvo/lokalny_instalator.py); numer = ile kroków już za nami.
// „gotowe” liczy się dopiero po końcu pracy (`trwa` false): po ostatnim zgłoszeniu instalatora panel włącza jeszcze rutyny.
const KROKI_MODELU = ["silnik", "model", "uruchamianie", "podpinanie"];
const krokModelu = (inst) => (!inst || inst.etap !== "gotowe" ? Math.max(0, KROKI_MODELU.indexOf(inst && inst.etap)) : inst.trwa ? KROKI_MODELU.length - 1 : KROKI_MODELU.length);
