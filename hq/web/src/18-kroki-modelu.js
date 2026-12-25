// Kroki instalacji modelu na tym komputerze: jedna lista dla Ustawień (33-model-lokalny.js) i pierwszego spotkania
// (37-poznajmy.js). Instalator podaje krok w polu `etap` (lokalny_instalator.rs); numer = ile kroków już za nami.
const KROKI_MODELU = ["silnik", "model", "uruchamianie", "podpinanie"];
const krokModelu = (inst) => (inst && inst.etap === "gotowe" ? KROKI_MODELU.length : Math.max(0, KROKI_MODELU.indexOf(inst && inst.etap)));
