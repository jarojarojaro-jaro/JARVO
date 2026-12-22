use jarvo_logika_panelu::hq_czytnik_omp::Czytnik;
use std::{fs, path::Path, time::Instant};
fn rss() -> String {
    fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .filter(|l| l.starts_with("VmRSS") || l.starts_with("VmHWM"))
        .collect::<Vec<_>>()
        .join(" ")
}
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mut cz = Czytnik::new();
    let mut out = String::new();
    println!("start {}", rss());
    for f in &a[1..] {
        let p = Path::new(f);
        let t = Instant::now();
        let o = cz.odpowiedzi(p);
        println!("czytanie {:?} {}", t.elapsed(), rss());
        for n in [200, 5000] {
            let t = Instant::now();
            let w = cz.os_sesji(Some(p), n, &[], false);
            println!("os {n} {:?} {}", t.elapsed(), rss());
            out += &format!("{}\n", serde_json::to_string(&w).unwrap());
            for k in w["wpisy"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|w| w["kroki"].as_array())
                .flatten()
            {
                for wpis in ["_", k["wpis"].as_str().unwrap()] {
                    if n == 200 {
                        out += &format!(
                            "{:?}\n",
                            cz.szczegoly(p, wpis, k["id"].as_str().unwrap())
                                .map(|s| s.wartosc.to_string())
                        );
                    }
                }
            }
        }
        out += &format!("{o:?} {}\n", cz.nr_liscia(Some(p)));
    }
    fs::write(&a[0], out).unwrap();
    println!("koniec {}", rss());
}
