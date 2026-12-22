use std::{ffi::OsString, fs, io, path::PathBuf};

#[derive(Debug)]
pub struct Entry {
    pub name: OsString,
    pub kind: fs::FileType,
}

pub struct Browser {
    path: PathBuf,
    entries: Vec<Entry>,
    hidden: bool,
}

impl Browser {
    pub fn open(path: PathBuf) -> io::Result<Self> {
        Self::scan(path.canonicalize()?, false)
    }

    fn scan(path: PathBuf, hidden: bool) -> io::Result<Self> {
        let mut entries = Vec::new();
        for item in fs::read_dir(&path)? {
            let item = item?;
            let name = item.file_name();
            if hidden || !name.as_encoded_bytes().starts_with(b".") {
                entries.push(Entry {
                    name,
                    kind: item.file_type()?,
                });
            }
        }
        entries.sort_unstable_by(|a, b| {
            b.kind
                .is_dir()
                .cmp(&a.kind.is_dir())
                .then_with(|| a.name.cmp(&b.name))
        });
        Ok(Self {
            path,
            entries,
            hidden,
        })
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn navigate(&mut self, command: &str) -> io::Result<()> {
        let mut hidden = self.hidden;
        let mut path = self.path.clone();
        match command {
            ".." => {
                path.pop();
            }
            "h" => hidden = !hidden,
            "r" => (),
            number => {
                let entry = number
                    .parse::<usize>()
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .and_then(|i| self.entries.get(i))
                    .filter(|e| e.kind.is_dir())
                    .ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidInput, "Выберите номер папки")
                    })?;
                path.push(&entry.name);
            }
        }
        // Replace the current listing only after the new scan succeeds.
        *self = Self::scan(path, hidden)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn browse_fixture() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("ferrum-{}", std::process::id()));
        fs::create_dir(&root)?;
        fs::create_dir(root.join("z"))?;
        fs::write(root.join("a"), "")?;
        fs::write(root.join(".hidden"), "")?;
        symlink("z", root.join("link"))?;
        let mut b = Browser::open(root.clone())?;
        let names: Vec<_> = b
            .entries()
            .iter()
            .map(|e| e.name.to_str().unwrap())
            .collect();
        assert_eq!(names, ["z", "a", "link"]);
        for cmd in ["0", "2", "3", "99", "bad"] {
            assert!(b.navigate(cmd).is_err());
        }
        b.navigate("1")?;
        assert!(b.entries().is_empty());
        b.navigate("..")?;
        b.navigate("h")?;
        assert_eq!(b.entries().len(), 4);
        fs::remove_dir(root.join("z"))?;
        assert!(b.navigate("1").is_err());
        assert_eq!(b.path(), root.canonicalize()?);
        assert_eq!(b.entries().len(), 4);
        b.navigate("r")?;
        assert_eq!(b.entries().len(), 3);
        fs::remove_dir_all(root)
    }

    #[test]
    fn parent_at_root_stays_at_root() -> io::Result<()> {
        let mut b = Browser::open("/".into())?;
        b.navigate("..")?;
        assert_eq!(b.path(), std::path::Path::new("/"));
        Ok(())
    }
}
