//! Odpowiednik skryptów POSIX z grupy.py i montaz.py dla Windows.
use std::env;
use std::io::{BufRead, Write};
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let exe = env::current_exe().unwrap();
    if exe.file_stem().unwrap() == "folder" {
        let dom = env::var_os("HERMES_HOME").unwrap();
        std::fs::write(Path::new(&dom).join("folder.argv"), env::args().nth(1).unwrap()).unwrap();
        return ExitCode::SUCCESS;
    }
    if exe.file_stem().unwrap() == "ffprobe" {
        println!("{}", r#"{"format":{"duration":"1.0"},"streams":[{"codec_type":"video","width":640,"height":360,"codec_name":"h264","r_frame_rate":"30/1"},{"codec_type":"audio","codec_name":"aac"}]}"#);
        return ExitCode::SUCCESS;
    }
    if exe.file_stem().unwrap() == "ffmpeg" {
        let args: Vec<String> = env::args().skip(1).collect();
        if args.windows(2).any(|w| w[0] == "-f" && w[1] == "image2pipe") {
            let codec = args
                .iter()
                .position(|a| a == "-vcodec")
                .and_then(|i| args.get(i + 1))
                .map(String::as_str)
                .unwrap_or("png");
            let data: &[u8] = if codec == "mjpeg" {
                &[0xff, 0xd8, 0xff, 0xd9]
            } else {
                &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]
            };
            let _ = std::io::stdout().write_all(data);
            return ExitCode::SUCCESS;
        }
        for (suf, data, ts) in [
            (".mp3", b"ID3fake-mp3".as_slice(), None),
            (".m4a", b"ID3fake-m4a".as_slice(), Some(1_795_853_200u64)),
        ] {
            if let Some(cel) = args.iter().rev().find(|a| a.ends_with(suf)) {
                if let Some(rodzic) = Path::new(cel).parent() {
                    let _ = std::fs::create_dir_all(rodzic);
                }
                let _ = std::fs::write(cel, data);
                if let Some(ts) = ts
                    && let Ok(f) = std::fs::OpenOptions::new().write(true).open(cel)
                {
                    let czas = std::time::UNIX_EPOCH + std::time::Duration::from_secs(ts);
                    let _ = f.set_times(std::fs::FileTimes::new().set_accessed(czas).set_modified(czas));
                }
                return ExitCode::SUCCESS;
            }
        }
        return ExitCode::from(1);
    }
    if exe.file_stem().unwrap() == "omp" {
        let stdin = std::io::stdin();
        let mut linia = String::new();
        while stdin.lock().read_line(&mut linia).unwrap_or(0) > 0 {
            if linia.contains("get_login_providers") {
                println!(
                    "{}",
                    r#"{"type": "response", "command": "get_login_providers", "data": {"providers": [{"id": "anthropic", "name": "Claude", "available": true, "authenticated": false}, {"id": "openai-codex-device", "name": "ChatGPT", "available": true, "authenticated": false}, {"id": "github-copilot", "name": "GitHub Copilot", "available": true, "authenticated": false}]}}"#
                );
                return ExitCode::SUCCESS;
            }
            if linia.contains("\"type\": \"login\"") || linia.contains("\"type\":\"login\"") {
                if linia.contains("openai-codex-device") {
                    println!(
                        "{}",
                        r#"{"type": "extension_ui_request", "method": "open_url", "url": "https://example.test/login", "instructions": "Wpisz kod ABCD-EFGH"}"#
                    );
                } else if linia.contains("anthropic") {
                    println!(
                        "{}",
                        r#"{"type": "extension_ui_request", "method": "input", "id": "q1", "title": "Wklej kod"}"#
                    );
                } else {
                    println!("{}", r#"{"type": "response", "command": "login", "success": false, "error": "brak"}"#);
                    return ExitCode::SUCCESS;
                }
            } else if linia.contains("extension_ui_response") {
                println!("{}", r#"{"type": "response", "command": "login", "success": true}"#);
                return ExitCode::SUCCESS;
            }
            linia.clear();
        }
        return ExitCode::SUCCESS;
    }
    if exe.file_stem().unwrap() == "jarvo-tts" {
        let args: Vec<String> = env::args().skip(1).collect();
        if let Some(pos) = args.iter().position(|a| a == "-o")
            && let Some(out) = args.get(pos + 1)
        {
            let mut data = b"RIFF".to_vec();
            data.extend(std::iter::repeat(0).take(60));
            data.extend(b"WAVEfmt ");
            std::fs::write(out, data).unwrap();
        }
        return ExitCode::SUCCESS;
    }
    let args: Vec<String> = env::args().skip(1).collect();
    if args.len() >= 2 && args[0] == "skrypt" {
        let nazwa = &args[1];
        let reszta = &args[2..];
        let dom = env::var_os("HERMES_HOME").unwrap();
        let mut linia = String::from(nazwa.as_str());
        for a in reszta {
            linia.push('\t');
            linia.push_str(a);
        }
        linia.push('\n');
        let mut log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(Path::new(&dom).join("skrypty.log"))
            .unwrap();
        log.write_all(linia.as_bytes()).unwrap();
        match nazwa.as_str() {
            "projekt" => {
                if reszta.len() >= 3 && reszta[0] == "efekt" {
                    let film = Path::new(&reszta[1]);
                    let rodzaj = &reszta[2];
                    let ziarno: i64 = reszta
                        .iter()
                        .position(|a| a == "--ziarno")
                        .and_then(|i| reszta.get(i + 1))
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1);
                    let dest = film
                        .parent()
                        .unwrap()
                        .join("dzwieki")
                        .join(format!("efekt-{rodzaj}-{ziarno}.wav"));
                    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
                    let mut data = b"RIFF".to_vec();
                    data.extend(std::iter::repeat(0).take(60));
                    data.extend(b"WAVEfmt ");
                    std::fs::write(&dest, data).unwrap();
                    let czas = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_795_853_000);
                    let f = std::fs::OpenOptions::new().write(true).open(&dest).unwrap();
                    f.set_times(std::fs::FileTimes::new().set_accessed(czas).set_modified(czas))
                        .unwrap();
                    let esc = dest.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
                    println!("{{\"plik\": \"{esc}\", \"szczyt\": 0.25}}");
                    return ExitCode::SUCCESS;
                }
                return ExitCode::SUCCESS;
            }
            "film" => {
                if let Some(pos) = reszta.iter().position(|a| a == "-o")
                    && reszta.first().map(String::as_str) == Some("lektor")
                    && let Some(out) = reszta.get(pos + 1)
                {
                    let dest = Path::new(out);
                    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
                    let mut data = b"RIFF".to_vec();
                    data.extend(std::iter::repeat(0).take(60));
                    data.extend(b"WAVEfmt ");
                    std::fs::write(dest, data).unwrap();
                    let czas = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_795_853_100);
                    let f = std::fs::OpenOptions::new().write(true).open(dest).unwrap();
                    f.set_times(std::fs::FileTimes::new().set_accessed(czas).set_modified(czas))
                        .unwrap();
                    return ExitCode::SUCCESS;
                }
                return ExitCode::SUCCESS;
            }
            "html_wideo" => return ExitCode::SUCCESS,
            _ => return ExitCode::from(2),
        }
    }
    let argv = ["flota", "stop", "--json", "t_5b554892", "odwołane przyciskiem w panelu"];
    if args.iter().map(String::as_str).ne(argv) {
        return ExitCode::from(3);
    }
    let dom = env::var_os("HERMES_HOME").unwrap();
    match std::fs::read_to_string(Path::new(&dom).join("scenariusz")).unwrap().as_str() {
        "blad" => ExitCode::from(2),
        "zywe" => {
            println!("{}", r#"{"kod":1,"lista_ok":true,"zatrzymane":["a","b"],"zywe":["a.scope"]}"#);
            ExitCode::FAILURE
        }
        "ok" => {
            println!("{}", r#"{"kod":0,"lista_ok":true,"zatrzymane":["a","b"],"zywe":[]}"#);
            ExitCode::SUCCESS
        }
        _ => ExitCode::from(4),
    }
}
