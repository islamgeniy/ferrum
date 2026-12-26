//! Times the parts of Ferrum that read folders and search them, without a window.
//! Run it with scripts/compare.py, which times the same work in macOS.
#[path = "../disk.rs"]
#[allow(dead_code)]
mod disk;
#[path = "../everywhere.rs"]
#[allow(dead_code)]
mod everywhere;
#[path = "../search.rs"]
#[allow(dead_code)]
mod search;

use ferrum::{
    order::{self, Column, Order},
    Browser,
};
use std::{
    os::unix::fs::MetadataExt,
    path::Path,
    time::{Duration, Instant},
};

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1_000.
}

fn main() {
    let words: Vec<_> = std::env::args().skip(1).collect();
    let words: Vec<_> = words.iter().map(String::as_str).collect();
    match words[..] {
        // Names in Finder's order, which is what appears first in a large folder.
        ["names", folder] => list(folder, Column::Name),
        // Sizes and dates too, in the order of the sizes.
        ["details", folder] => list(folder, Column::Size),
        ["search", folder, ref queries @ ..] => find(folder, queries),
        ["fresh", folder, name] => fresh(Path::new(folder), name),
        ["mac", ref queries @ ..] => mac(queries),
        _ => panic!("names|details|search|fresh FOLDER"),
    }
}

fn list(folder: &str, column: Column) {
    let path = Path::new(folder).canonicalize().unwrap();
    order::set(&path, Order::new(column));
    let start = Instant::now();
    let browser = Browser::open(path).unwrap();
    println!("{:.3} {}", ms(start), browser.entries().len());
}

type Worker = (
    std::sync::mpsc::Sender<search::Query>,
    async_channel::Receiver<search::Update>,
);

fn worker(root: &Path, interval: Duration) -> Worker {
    let meta = root.metadata().unwrap();
    let (updates, inbox) = async_channel::bounded(1);
    let id = (meta.dev(), meta.ino());
    let send = search::start(root.to_owned(), id, false, interval, updates).unwrap();
    (send, inbox)
}

/// The first query reads every folder. The others use what is known then.
fn find(folder: &str, queries: &[&str]) {
    let root = Path::new(folder).canonicalize().unwrap();
    let (send, inbox) = worker(&root, Duration::from_secs(3_600));
    for query in queries {
        let start = Instant::now();
        send.send((*query).into()).unwrap();
        let (_, found) = inbox.recv_blocking().unwrap();
        println!("{:.3} {}", ms(start), found.unwrap().hits.len());
    }
}

/// How long it takes until a new file is found, as in an open search.
fn fresh(folder: &Path, name: &str) {
    let root = folder.canonicalize().unwrap();
    let (send, inbox) = worker(&root, search::INTERVAL);
    send.send(name.into()).unwrap();
    assert!(inbox.recv_blocking().unwrap().1.unwrap().hits.is_empty());
    std::fs::write(root.join(format!("{name}.txt")), "").unwrap();
    let start = Instant::now();
    while inbox.recv_blocking().unwrap().1.unwrap().hits.is_empty() {
        assert!(
            start.elapsed().as_secs() < 20,
            "The new file was never found"
        );
    }
    println!("{:.3} 1", ms(start));
}

/// Read the whole Mac once, and then search it. Spotlight is not asked.
fn mac(queries: &[&str]) {
    let start = Instant::now();
    disk::refresh();
    while disk::now().1 {
        std::thread::sleep(Duration::from_millis(1));
    }
    let disk = disk::now().0.unwrap();
    println!("{:.3} {}", ms(start), disk.len());
    for query in queries {
        let start = Instant::now();
        let wanted = search::Wanted::new(&(*query).into());
        let (found, _) = disk.find(&wanted, usize::MAX, &mut || false).unwrap();
        println!("{:.3} {}", ms(start), found.len());
    }
}
