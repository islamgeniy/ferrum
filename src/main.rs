use ferrum::Browser;
use std::io::{self, Write};

fn main() -> io::Result<()> {
    let mut browser = Browser::open(
        std::env::args_os()
            .nth(1)
            .unwrap_or_else(|| ".".into())
            .into(),
    )?;
    loop {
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
        let mut line = String::new();
        if io::stdin().read_line(&mut line)? == 0 || line.trim() == "q" {
            return Ok(());
        }
        if let Err(error) = browser.navigate(line.trim()) {
            eprintln!("{error}");
        }
    }
}
