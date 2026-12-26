//! A Pond without a window, for tests and scripts.
//!
//! Every event is one line on standard output. `leave` on standard input, or a time limit, ends
//! it. The exit code says how a sending went: 0 arrived, 1 failed, 2 wrong usage, 3 declined,
//! 4 cancelled, 5 nobody of that name was found.

use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use pond_core::{Answer, Command, Config, Engine, Event, Outcome, PeerId, TransferId, Tuning};

const USAGE: &str = "pond-cli --home DIR [options]
  --folder DIR            where received files go (default: HOME/received, which is made)
  --name NAME             what to be called
  --port PORT             0 is any free one
  --no-discovery          don't look for others, and don't be found
  --loopback              look for others on this computer only
  --visit ADDRESS         find a device by address; can be given again
  --accept always|once|never   answer offers; without it they stay open
  --send PATH...          what to send, up to the next option
  --to NAME               whom to send it to; without it, whoever comes first
  --transfers N           leave after N transfers have ended
  --seconds N             leave after N seconds";

#[derive(Default)]
struct Options {
    home: Option<PathBuf>,
    folder: Option<PathBuf>,
    name: Option<String>,
    port: Option<u16>,
    no_discovery: bool,
    loopback: bool,
    visits: Vec<String>,
    accept: Option<Answer>,
    send: Vec<PathBuf>,
    to: Option<String>,
    transfers: Option<usize>,
    seconds: Option<u64>,
}

fn options() -> Result<Options, String> {
    let mut options = Options::default();
    let mut arguments = std::env::args().skip(1).peekable();
    while let Some(option) = arguments.next() {
        if option == "--no-discovery" {
            options.no_discovery = true;
            continue;
        }
        if option == "--loopback" {
            options.loopback = true;
            continue;
        }
        if option == "--send" {
            while let Some(path) = arguments.next_if(|next| !next.starts_with("--")) {
                options.send.push(path.into());
            }
            continue;
        }
        let value = arguments
            .next()
            .ok_or_else(|| format!("{option} needs a value"))?;
        let number = || value.parse().map_err(|_| format!("{value} is no number"));
        match option.as_str() {
            "--home" => options.home = Some(value.into()),
            "--folder" => options.folder = Some(value.into()),
            "--name" => options.name = Some(value),
            "--port" => {
                options.port = Some(value.parse().map_err(|_| format!("{value} is no port"))?);
            }
            "--visit" => options.visits.push(value),
            "--accept" => {
                options.accept = Some(match value.as_str() {
                    "always" => Answer::AcceptAlways,
                    "once" => Answer::Accept,
                    "never" => Answer::Decline,
                    _ => return Err(format!("{value} is no answer")),
                });
            }
            "--to" => options.to = Some(value),
            "--transfers" => options.transfers = Some(number()? as usize),
            "--seconds" => options.seconds = Some(number()?),
            _ => return Err(format!("{option} is unknown")),
        }
    }
    Ok(options)
}

fn main() -> ExitCode {
    let options = match options() {
        Ok(options) => options,
        Err(what) => return wrong(&what),
    };
    let Some(home) = options.home.clone() else {
        return wrong("--home is needed");
    };
    let folder = options.folder.clone().unwrap_or_else(|| {
        let folder = home.join("received");
        let _ = std::fs::create_dir_all(&folder);
        folder
    });
    let config = Config {
        folder,
        home,
        name: options.name.clone(),
        port: options.port,
        discovery: !options.no_discovery,
    };
    let tuning = Tuning {
        loopback: options.loopback,
        ..Tuning::default()
    };
    let link = match Engine::start_with(config, tuning) {
        Ok(link) => link,
        Err(error) => {
            eprintln!("Can't start: {error}");
            return ExitCode::from(1);
        }
    };
    let command = {
        let commands = link.commands.clone();
        move |command| {
            let _ = commands.try_send(command);
        }
    };
    for address in &options.visits {
        command(Command::Visit {
            address: address.clone(),
        });
    }
    let from_input = command.clone();
    thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if line.trim() == "leave" {
                from_input(Command::Leave);
            }
        }
    });
    if let Some(seconds) = options.seconds {
        let command = command.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(seconds));
            command(Command::Leave);
        });
    }
    let started = Instant::now();
    let mut sent = None;
    let mut ended = 0;
    let mut code = if options.send.is_empty() { 0 } else { 5 };
    while let Ok(event) = link.events.recv_blocking() {
        let line = format!("{:8.3} {}", started.elapsed().as_secs_f64(), told(&event));
        if writeln!(io::stdout(), "{line}").is_err() {
            command(Command::Leave);
        }
        match event {
            Event::Peer(peer)
                if sent.is_none()
                    && !options.send.is_empty()
                    && options.to.as_ref().is_none_or(|name| *name == peer.name) =>
            {
                let transfer = random_id();
                sent = Some(transfer);
                command(Command::Send {
                    transfer,
                    to: peer.id,
                    paths: options.send.clone(),
                });
            }
            Event::Offered {
                transfer,
                accepted: false,
                ..
            } => {
                if let Some(answer) = options.accept {
                    command(Command::Answer { transfer, answer });
                }
            }
            Event::Ended { transfer, outcome } => {
                ended += 1;
                if sent == Some(transfer) {
                    code = match outcome {
                        Outcome::Arrived { .. } => 0,
                        Outcome::Failed(_) => 1,
                        Outcome::Declined => 3,
                        Outcome::Cancelled { .. } => 4,
                    };
                }
                let is_enough = match options.transfers {
                    Some(transfers) => ended >= transfers,
                    None => sent == Some(transfer),
                };
                if is_enough {
                    command(Command::Leave);
                }
            }
            _ => {}
        }
    }
    ExitCode::from(code)
}

fn wrong(what: &str) -> ExitCode {
    eprintln!("{what}\n{USAGE}");
    ExitCode::from(2)
}

/// An event on one line, with ids short enough to compare by eye.
fn told(event: &Event) -> String {
    match event {
        Event::Me(me) => format!(
            "me {} {:?} {:?} folder={} at={}",
            peer(me.id),
            me.name,
            me.kind,
            me.folder.display(),
            me.addresses
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",")
        ),
        Event::Peer(them) => format!(
            "peer {} {:?} {:?} known={} always={}",
            peer(them.id),
            them.name,
            them.kind,
            them.known,
            them.always_accept
        ),
        Event::Gone(id) => format!("gone {}", peer(*id)),
        Event::Sending {
            transfer,
            to,
            contents,
        } => format!("sending {} to={} {contents:?}", short(transfer), peer(*to)),
        Event::Offered {
            transfer,
            from,
            contents,
            words,
            accepted,
        } => format!(
            "offered {} from={} words={words:?} accepted={accepted} {contents:?}",
            short(transfer),
            peer(*from)
        ),
        Event::Words { transfer, words } => format!("words {} {words:?}", short(transfer)),
        Event::Moving {
            transfer,
            arrived,
            total,
            speed,
            left,
            stalled,
        } => format!(
            "moving {} {arrived}/{total} speed={speed} left={left:?} stalled={stalled}",
            short(transfer)
        ),
        Event::Ended { transfer, outcome } => format!("ended {} {outcome:?}", short(transfer)),
        Event::NotFound { address } => format!("notfound {address}"),
        Event::Trouble(trouble) => format!("trouble {trouble:?}"),
    }
}

fn peer(id: PeerId) -> String {
    hex(&id.0[..4])
}

fn short(id: &TransferId) -> String {
    hex(&id.0[..4])
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn random_id() -> TransferId {
    let mut id = [0; 16];
    getrandom::fill(&mut id).expect("the system has random numbers");
    TransferId(id)
}
