#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[derive(Debug, PartialEq)]
struct Args {
    demo: bool,
    app: Option<u32>,
}

fn parse_args(args: impl Iterator<Item = String>) -> Option<Args> {
    let mut parsed = Args { demo: false, app: None };
    for arg in args {
        match arg.as_str() {
            "--demo" => parsed.demo = true,
            id if parsed.app.is_none() => parsed.app = Some(id.parse().ok().filter(|id| *id != 0)?),
            _ => return None,
        }
    }
    Some(parsed)
}

fn main() -> Result<(), slint::PlatformError> {
    let Some(args) = parse_args(std::env::args().skip(1)) else {
        eprintln!("uso: sam [--demo] [ID do jogo]");
        std::process::exit(2);
    };
    match args.app {
        Some(app) => {
            // SAFETY: nenhuma outra thread existe ainda.
            unsafe { std::env::set_var("SteamAppId", app.to_string()) };
            sam::ui_game::run(app, args.demo)
        }
        None => sam::ui_games::run(args.demo),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_args() {
        let parse = |line: &str| parse_args(line.split_whitespace().map(String::from));
        assert_eq!(parse(""), Some(Args { demo: false, app: None }));
        assert_eq!(parse("480"), Some(Args { demo: false, app: Some(480) }));
        assert_eq!(parse("--demo"), Some(Args { demo: true, app: None }));
        assert_eq!(parse("--demo 410210"), Some(Args { demo: true, app: Some(410210) }));
        assert_eq!(parse("abc"), None);
        assert_eq!(parse("480 10"), None);
    }
}
