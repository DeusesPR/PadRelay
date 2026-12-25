//! Console configuration, file exchange and scriptable checks. The GUI and
//! console both use the same library, assignment rules and runtime mapper.
mod conf;
mod document;
mod edit;
mod interrupt;
mod options;
mod play;
mod preview;
mod simulate;
mod terminal;
use crate::{
    actions, axis,
    health::Health,
    layout::INPUTS,
    profiles::{self, Store},
};
use document::Document;
use options::Args;
use std::io::{self, Write};

const HELP: &str = r#"PadRelay · controller tools

  padrelay-next help | version | controls | profiles
  padrelay-next doctor | devices
  padrelay-next sign-in status | enable | disable
  padrelay-next wake status | enable  (Windows)
  padrelay-next run [--max-players 1..4] [--no-watch] [--verbose] [--steam-input] [--stdio]
  padrelay-next launch -- PROGRAM [ARG ...]
  padrelay-next preview [--offline | --steam-input]
  padrelay-next configure
  padrelay-next simulate [--script FILE|-]
  padrelay-next show | reset
  padrelay-next map INPUT ACTION [--also ACTION] [--mode MODE] [--rate HZ] [--delay MS]
  padrelay-next switch NAME INPUT [--second INPUT] [--hold-ms MS] [--toggle]
  padrelay-next axis SOURCE [--target OUTPUT] [--deadzone N] [--sensitivity %]
                [--curve linear|precision|aggressive] [--response axial|radial]
                [--invert-x on|off] [--invert-y on|off] [--activation SHORTCUT|always]
                [--soft %] [--threshold %]
  padrelay-next rumble PERCENT
  padrelay-next validate FILE
  padrelay-next preset list | NAME [--apply]
  padrelay-next export NEW.json [--sounds] [--earlier]
  padrelay-next import FILE [--changes|--apply] [--index N] [--sounds] [--accept-warnings]

The Windows terminal command is PadRelay-Next-CLI.exe. Opening the desktop app
without arguments starts the shared editor. The earlier padrelay configure
command is now padrelay-next configure.

Edit Default or select a saved game with --game NAME. Use --set NAME on map
or axis to edit a set. Use --profile FILE.json or FILE.conf to work on a
separate file instead. Import reviews a layout until you add --apply.
Use import FILE --changes to compare against Default or the selected game.

For gyro mouse, each --deadzone step is 0.25 degrees/second (4 means 1 degree/second).
For trackpad mouse it sets the touch noise filter. Other axes use percent travel.
Gyro shortcuts accept controller inputs, key IDs or mouse buttons. Use + for all
or | for any. Hold is the default. Quote combinations in your shell.
  --activation "lt+rpad-touch"    --activation "toggle:lb|rb"
  --activation "pause:key-162+mouse-right"

Turn on PadRelay and use direct input. The launch command then keeps SDL
games from also reading the physical Steam Controller. Outside direct play
it runs the game unchanged. Close and relaunch the game to change this.

Modes   held, toggle, rapid, rapid-toggle, tap, long, double, press, release,
        press-release. Use 1..25 Hz for rapid modes or 50..3000 ms for timing.

Examples
  padrelay-next map l4 a
  padrelay-next map steam open-editor
  padrelay-next switch Alternate l5 --hold-ms 250
  padrelay-next map r4 x --set Alternate --mode rapid --rate 12
  padrelay-next axis left-stick --deadzone 10 --curve precision
  padrelay-next export MyLayout.json
"#;

fn controls() -> String {
    let mut text = format!(
        "Buttons\n{}\n\nAxes\n{}\n\nActions\nnone\tUnassigned\n",
        INPUTS.join(" "),
        axis::NAMES.join(" ")
    );
    for (name, label) in actions::IDS.iter().zip(actions::LABELS).skip(1) {
        if *name != "open-app" {
            text.push_str(&format!("{name}\t{label}\n"));
        }
    }
    text
}

struct CliError {
    code: i32,
    message: String,
}

impl From<String> for CliError {
    fn from(message: String) -> Self {
        Self { code: 1, message }
    }
}

fn execute(args: Args) -> Result<String, CliError> {
    match args.verb.as_str() {
        "version" => Ok(format!("PadRelay {}\n", crate::build_label())),
        "help" => Ok(HELP.to_owned()),
        "controls" => Ok(controls()),
        "profiles" => Ok(Store::open(&profiles::root()?)?
            .load()?
            .names()
            .map(|name| format!("{name}\n"))
            .collect()),
        "run" => Ok(play::run(&args)?),
        "preview" => Ok(preview::run(&args)?),
        "devices" => Ok(preview::devices(&args)?),
        "doctor" => {
            let health = Health::scan();
            let doc = Document::open(&args, false)?;
            Ok(format!(
                "{}\nLayout ready · {} sets\n",
                health.summary(),
                doc.layout.layer_count()
            ))
        }
        "import" | "validate" => {
            document::import(&args)?;
            Ok(String::new())
        }
        "preset" => Ok(document::preset(&args)?),
        "sign-in" => crate::signin::cli_command_code(&args.words[0])
            .map_err(|(code, message)| CliError { code, message }),
        #[cfg(windows)]
        "wake" => Ok(crate::wake::cli(&args.words[0])?),
        #[cfg(not(windows))]
        "wake" => Err("Controller wake setup requires Windows.".to_string().into()),
        "export" => {
            let doc = Document::open(&args, false)?;
            let dest = std::path::absolute(&args.words[0]).map_err(|e| e.to_string())?;
            let proposal = doc.proposal();
            if args.has("earlier") {
                for note in doc.layout.earlier_changes() {
                    eprintln!("Note: {note}")
                }
                proposal.export_for_earlier_versions(&doc.store, &dest, args.has("sounds"))?;
            } else {
                proposal.export(&doc.store, &dest, args.has("sounds"))?;
            }
            Ok("Layout exported.\n".into())
        }
        "configure" => Ok(terminal::configure(Document::open(&args, true)?)?),
        "simulate" => Ok(simulate::run(&args)?),
        "show" => Ok(Document::open(&args, false)?.show()?),
        "map" | "axis" | "switch" | "reset" | "rumble" => {
            let mut doc = Document::open(&args, true)?;
            edit::apply(&mut doc, &args)?;
            doc.save()?;
            Ok(format!("Saved {}.\n", doc.title))
        }
        _ => Err("Use help to list commands.".to_owned().into()),
    }
}

pub fn entry() -> i32 {
    // Game arguments belong to the game, including flags, paths that aren't
    // Unicode, and literal shell metacharacters.
    let mut raw = std::env::args_os().skip(1).peekable();
    if raw.peek().is_some_and(|arg| arg == "launch") {
        raw.next();
        return crate::game_launch::run(raw).unwrap_or_else(|error| {
            eprintln!("PadRelay: {error}");
            1
        });
    }
    let args = raw
        .map(|s| {
            s.into_string()
                .map_err(|_| CliError::from("Use Unicode arguments.".to_owned()))
        })
        .collect::<Result<Vec<_>, _>>();
    let result = args
        .and_then(|v| Args::parse(v.into_iter()).map_err(CliError::from))
        .and_then(execute);
    match result {
        Ok(text) => match io::stdout().lock().write_all(text.as_bytes()) {
            Ok(()) => 0,
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => 0,
            Err(e) => {
                eprintln!("PadRelay: {e}");
                1
            }
        },
        Err(e) => {
            eprintln!("PadRelay: {}", e.message);
            e.code
        }
    }
}
