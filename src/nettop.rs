use std::{
    fs::File,
    io::{BufRead, BufReader},
    os::fd::{FromRawFd, OwnedFd},
    process::{Child, Command, Stdio},
    ptr,
    sync::mpsc::{self, Receiver},
    thread,
};

use anyhow::{Context, Result};

use crate::usage::Traffic;

#[derive(Debug, PartialEq)]
pub struct Row {
    pub name: String,
    pub pid: i32,
    pub traffic: Traffic,
}

pub type Sample = Vec<Row>;

pub struct Stream {
    child: Child,
    samples: Receiver<Sample>,
}

impl Stream {
    pub fn start(seconds: u32) -> Result<Self> {
        // nettop block-buffers its output unless stdout is a terminal.
        let (reader, terminal) = open_terminal()?;
        let child = Command::new("/usr/bin/nettop")
            .args(["-P", "-x", "-d", "-n", "-t", "external"])
            .args(["-J", "bytes_in,bytes_out", "-s", "1"])
            .args(["-L", &(seconds + 1).to_string()])
            // nettop spins at full CPU when stdin is at end of file.
            .stdin(Stdio::from(terminal.try_clone()?))
            .stdout(Stdio::from(terminal))
            .stderr(Stdio::null())
            .spawn()
            .context("could not start nettop")?;

        let (sender, samples) = mpsc::channel();
        thread::spawn(move || {
            read_samples(BufReader::new(reader), |sample| sender.send(sample).is_ok());
        });
        Ok(Self { child, samples })
    }

    pub fn samples(&self) -> impl Iterator<Item = Sample> {
        self.samples.iter()
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn open_terminal() -> Result<(File, OwnedFd)> {
    let (mut main, mut terminal) = (-1, -1);
    // SAFETY: both descriptors are valid out-pointers; the optional arguments may be null.
    let status = unsafe {
        libc::openpty(
            &raw mut main,
            &raw mut terminal,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        )
    };
    if status != 0 {
        return Err(std::io::Error::last_os_error()).context("could not open a pseudo-terminal");
    }
    // SAFETY: openpty succeeded, so both descriptors are open and owned only here.
    let (main, terminal) = unsafe { (OwnedFd::from_raw_fd(main), OwnedFd::from_raw_fd(terminal)) };
    for descriptor in [&main, &terminal] {
        close_on_exec(descriptor)?;
    }
    Ok((File::from(main), terminal))
}

fn close_on_exec(descriptor: &OwnedFd) -> Result<()> {
    use std::os::fd::AsRawFd;
    // SAFETY: the descriptor is open for the duration of the call.
    let status = unsafe { libc::fcntl(descriptor.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
    if status == -1 {
        return Err(std::io::Error::last_os_error()).context("could not configure the terminal");
    }
    Ok(())
}

fn read_samples(mut input: impl BufRead, mut emit: impl FnMut(Sample) -> bool) {
    let mut current: Option<Sample> = None;
    let mut has_time_column = false;
    let mut bytes = Vec::new();

    // A closed pseudo-terminal reports an error instead of end of file.
    while matches!(input.read_until(b'\n', &mut bytes), Ok(count) if count > 0) {
        let text = String::from_utf8_lossy(&bytes);
        let line = text.trim_end();
        if line.ends_with(",bytes_in,bytes_out,") {
            has_time_column = line.starts_with("time,");
            if let Some(sample) = current.replace(Sample::new())
                && !emit(sample)
            {
                return;
            }
        } else if let (Some(sample), Some(row)) = (&mut current, parse_row(line, has_time_column)) {
            sample.push(row);
        }
        bytes.clear();
    }
    if let Some(sample) = current {
        emit(sample);
    }
}

fn parse_row(line: &str, has_time_column: bool) -> Option<Row> {
    if line.contains("<->") {
        return None;
    }
    let line = if has_time_column {
        line.split_once(',')?.1
    } else {
        line
    };
    let mut fields = line.strip_suffix(',')?.rsplitn(3, ',');
    let up = fields.next()?.parse().ok()?;
    let down = fields.next()?.parse().ok()?;
    let (name, pid) = fields.next()?.trim_end_matches(',').rsplit_once('.')?;
    Some(Row {
        name: name.trim().to_owned(),
        pid: pid.parse().ok()?,
        traffic: Traffic { down, up },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples(input: &str) -> Vec<Sample> {
        let mut samples = Vec::new();
        read_samples(input.as_bytes(), |sample| {
            samples.push(sample);
            true
        });
        samples
    }

    #[test]
    fn reads_every_sample_in_the_process_fixture() {
        let samples = samples(include_str!("../tests/fixtures/nettop-processes.csv"));
        assert_eq!(samples.len(), 3);
        for sample in &samples {
            assert_eq!(sample.len(), 25);
        }
        assert_eq!(samples[0][0].name, "apsd");
        assert_eq!(samples[0][0].pid, 400);
    }

    #[test]
    fn skips_connections_in_the_connection_fixture() {
        let samples = samples(include_str!("../tests/fixtures/nettop-connections.csv"));
        assert_eq!(samples.len(), 3);
        assert!(samples.iter().flatten().all(|row| row.pid >= 400));
        assert!(samples[0].iter().any(|row| row.name == "Slack Helper"));
    }

    #[test]
    fn splits_the_pid_at_the_last_dot() {
        let row = parse_row("com.example.vpn.548,10,20,", false).unwrap();
        assert_eq!(row.name, "com.example.vpn");
        assert_eq!(row.pid, 548);
        assert_eq!(row.traffic, Traffic { down: 10, up: 20 });
    }

    #[test]
    fn accepts_an_optional_time_column() {
        let samples = samples("time,,bytes_in,bytes_out,\r\n10:00:00.000001,curl.42,5,6,\r\n");
        assert_eq!(samples[0][0].name, "curl");
        assert_eq!(samples[0][0].traffic, Traffic { down: 5, up: 6 });
    }

    #[test]
    fn ignores_malformed_rows() {
        for line in ["", "curl", "curl.42", "curl.x,1,2,", "curl.42,-1,2,"] {
            assert_eq!(parse_row(line, false), None, "{line}");
        }
    }
}
