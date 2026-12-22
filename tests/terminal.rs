use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{ChildStdin, ChildStdout, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

struct Fixture(PathBuf);

impl Fixture {
    fn new(label: &str) -> io::Result<Self> {
        let path = std::env::temp_dir().join(format!("ferrum-cli-{label}-{}", std::process::id()));
        fs::create_dir(&path)?;
        Ok(Self(path.canonicalize()?))
    }

    fn run(
        &self,
        interact: impl FnOnce(ChildStdin, &mut BufReader<ChildStdout>) -> io::Result<()>,
    ) -> io::Result<(String, String)> {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ferrum"))
            .arg(&self.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());

        // Keep the deadline active even while the test is blocked reading a prompt.
        thread::scope(|scope| {
            let watchdog = scope.spawn(move || {
                let start = Instant::now();
                while child.try_wait()?.is_none() {
                    if start.elapsed() >= Duration::from_secs(10) {
                        let _ = child.kill();
                        child.wait()?;
                        return Err(io::Error::new(io::ErrorKind::TimedOut, "Ferrum stalled"));
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                child.wait_with_output()
            });
            let interaction = interact(input, &mut output);
            let result = watchdog.join().unwrap()?;
            interaction?;
            assert!(result.status.success());
            let mut remaining = String::new();
            output.read_to_string(&mut remaining)?;
            Ok((remaining, String::from_utf8(result.stderr).unwrap()))
        })
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// Wait for each flushed prompt before changing the fixture or sending a command.
fn listing(output: &mut impl BufRead) -> io::Result<String> {
    let mut bytes = Vec::new();
    output.read_until(b'>', &mut bytes)?;
    if !bytes.ends_with(b" >") {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "missing prompt",
        ));
    }
    Ok(String::from_utf8(bytes).unwrap())
}

#[test]
fn navigates_recovers_refreshes_and_quits() -> io::Result<()> {
    let root = Fixture::new("navigation")?;
    let folder = root.0.join("folder");
    fs::create_dir(&folder)?;
    fs::write(folder.join("nested"), "")?;
    fs::write(root.0.join(".secret"), "")?;
    let (remaining, errors) = root.run(|mut input, output| {
        let initial = listing(output)?;
        assert!(initial.contains("1  \"folder\"/"));
        assert!(!initial.contains(".secret"));
        assert!(!initial.contains("nested"));

        writeln!(input, "bad")?;
        assert_eq!(listing(output)?.trim(), initial.trim());
        writeln!(input, "1")?;
        let nested = listing(output)?;
        assert!(nested.contains(&format!("{folder:?}")));
        assert!(nested.contains("1  \"nested\""));
        writeln!(input, "..")?;
        assert_eq!(listing(output)?.trim(), initial.trim());

        writeln!(input, "h")?;
        assert!(listing(output)?.contains("2  \".secret\""));
        fs::write(root.0.join("new"), "")?;
        writeln!(input, "r")?;
        let refreshed = listing(output)?;
        assert!(refreshed.contains("2  \".secret\""));
        assert!(refreshed.contains("3  \"new\""));

        writeln!(input, "q\nh")?;
        Ok(())
    })?;
    assert_eq!(errors.lines().count(), 1);
    assert!(remaining.trim().is_empty());
    Ok(())
}

#[test]
fn eof_exits_after_first_listing() -> io::Result<()> {
    let root = Fixture::new("eof")?;
    let (output, errors) = root.run(|_, _| Ok(()))?;
    assert!(errors.is_empty());
    assert_eq!(output.matches(&format!("{:?}", root.0)).count(), 1);
    Ok(())
}

#[test]
fn piped_commands_use_the_previous_listing() -> io::Result<()> {
    let root = Fixture::new("pipeline")?;
    fs::create_dir_all(root.0.join("outer/inner"))?;
    let (output, errors) = root.run(|mut input, output| {
        writeln!(input, "1\n1\n..\nq")?;
        drop(input);
        for relative in ["", "outer", "outer/inner", "outer"] {
            let path = if relative.is_empty() {
                root.0.clone()
            } else {
                root.0.join(relative)
            };
            assert!(listing(output)?
                .trim_start()
                .starts_with(&format!("{path:?}")));
        }
        Ok(())
    })?;
    assert!(output.trim().is_empty());
    assert!(errors.is_empty());
    Ok(())
}
