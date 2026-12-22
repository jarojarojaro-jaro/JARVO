//! Odpowiednik skryptów POSIX z grupy.py i montaz.py dla Windows.
use std::env;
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
        println!("{}", r#"{"format":{"duration":"1.0"},"streams":[{"codec_type":"video","width":640,"height":360,"codec_name":"h264","r_frame_rate":"30/1"}]}"#);
        return ExitCode::SUCCESS;
    }
    let argv = ["flota", "stop", "--json", "t_5b554892", "odwołane przyciskiem w panelu"];
    if env::args().skip(1).ne(argv) {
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
