use ferrum::{BackgroundBrowser, Browser};
use std::{
    io::{self, IsTerminal, Write},
    sync::mpsc,
    thread,
};

enum Event {
    Scanned,
    Input(io::Result<Option<String>>),
}

fn read_command() -> io::Result<Option<String>> {
    let mut line = String::new();
    let count = io::stdin().read_line(&mut line)?;
    Ok((count != 0 && line.trim() != "q").then_some(line))
}

fn display(browser: &Browser) -> io::Result<()> {
    println!("\n{:?}", browser.path());
    for (i, entry) in browser.entries().iter().enumerate() {
        let tag = if entry.kind.is_dir() {
            "/"
        } else if entry.kind.is_symlink() {
            "@"
        } else {
            ""
        };
        println!("{:>4}  {:?}{}", i + 1, entry.name, tag);
    }
    print!("Номер папки · .. вверх · h скрытые · r обновить · q выход > ");
    io::stdout().flush()?;
    Ok(())
}

fn main() -> io::Result<()> {
    let path = std::env::args_os().nth(1).unwrap_or_else(|| ".".into());
    let (send, events) = mpsc::sync_channel(1);
    let wake = send.clone();
    let mut browser = BackgroundBrowser::open_with_notify(path.into(), move || {
        let _ = wake.send(Event::Scanned);
    })?;

    let interactive = io::stdin().is_terminal();
    if interactive {
        thread::Builder::new()
            .name("terminal-input".into())
            .spawn(move || loop {
                let line = read_command();
                let done = !matches!(line, Ok(Some(_)));
                if send.send(Event::Input(line)).is_err() || done {
                    break;
                }
            })?;
    }

    let mut waiting = true;
    loop {
        // Scripts depend on each command seeing the previous command's result.
        let event = if interactive || waiting {
            events
                .recv()
                .map_err(|_| io::Error::other("Browser disconnected"))?
        } else {
            Event::Input(read_command())
        };
        match event {
            Event::Scanned => {
                let Some(result) = browser.poll() else {
                    continue;
                };
                if let Err(error) = result {
                    if browser.current().is_none() {
                        return Err(error);
                    }
                    eprintln!("{error}");
                }
                waiting = false;
            }
            Event::Input(line) => {
                let Some(line) = line? else { return Ok(()) };
                match browser.request(line.trim()) {
                    Ok(()) => {
                        waiting = true;
                        continue;
                    }
                    Err(error) => eprintln!("{error}"),
                }
            }
        }
        if let Some(current) = browser.current() {
            display(current)?;
        }
    }
}
