use std::{
    fs::File,
    io::{BufRead, BufReader},
    net::IpAddr,
    os::fd::{FromRawFd, OwnedFd},
    process::{Child, Command, Stdio},
    ptr,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

use anyhow::{Context, Result, bail};

use crate::usage::Traffic;

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub name: String,
    pub pid: i32,
    pub traffic: Traffic,
    pub connections: Vec<Connection>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Connection {
    pub remote: Option<Endpoint>,
    pub uses_vpn: bool,
    pub traffic: Traffic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Endpoint {
    pub address: IpAddr,
    pub port: u16,
}

pub type Sample = Vec<Row>;

pub struct Stream {
    child: Child,
    samples: Receiver<Sample>,
}

impl Stream {
    pub fn start(seconds: Option<u32>) -> Result<Self> {
        // The first sample is cumulative, so ask for one more. Zero means no limit.
        let count = seconds.map_or(0, |seconds| seconds + 1);
        // nettop block-buffers its output unless stdout is a terminal.
        let (reader, terminal) = open_terminal()?;
        let child = Command::new("/usr/bin/nettop")
            .args(["-x", "-d", "-n", "-t", "external"])
            .args(["-J", "interface,bytes_in,bytes_out", "-s", "1"])
            .args(["-L", &count.to_string()])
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

    pub fn try_next(&self) -> Result<Option<Sample>> {
        match self.samples.try_recv() {
            Ok(sample) => Ok(Some(sample)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => bail!("nettop stopped unexpectedly"),
        }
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
    let mut columns = Columns::default();
    let mut bytes = Vec::new();

    // A closed pseudo-terminal reports an error instead of end of file.
    while matches!(input.read_until(b'\n', &mut bytes), Ok(count) if count > 0) {
        let text = String::from_utf8_lossy(&bytes);
        let line = text.trim_end();
        if line.ends_with(",bytes_in,bytes_out,") {
            columns = Columns::from_header(line);
            if let Some(sample) = current.replace(Sample::new())
                && !emit(sample)
            {
                return;
            }
        } else if let Some(sample) = &mut current {
            add_line(sample, line, &columns);
        }
        bytes.clear();
    }
    if let Some(sample) = current {
        emit(sample);
    }
}

fn add_line(sample: &mut Sample, line: &str, columns: &Columns) {
    let Some(line) = columns.split(line) else {
        return;
    };
    if let Some((_, remote)) = line.name.split_once("<->") {
        if let Some(row) = sample.last_mut() {
            row.connections.push(Connection {
                remote: parse_endpoint(remote),
                uses_vpn: is_tunnel(line.interface),
                traffic: line.traffic,
            });
        }
    } else if let Some((name, pid)) = line.name.rsplit_once('.')
        && let Ok(pid) = pid.parse()
    {
        sample.push(Row {
            name: name.trim().to_owned(),
            pid,
            traffic: line.traffic,
            connections: Vec::new(),
        });
    }
}

#[derive(Default)]
struct Columns {
    has_time: bool,
    names: Vec<String>,
}

struct Line<'a> {
    name: &'a str,
    interface: &'a str,
    traffic: Traffic,
}

impl Columns {
    fn from_header(header: &str) -> Self {
        let has_time = header.starts_with("time,");
        let header = header.strip_prefix("time,").unwrap_or(header);
        let names = header.split(',').filter(|name| !name.is_empty());
        Self {
            has_time,
            names: names.map(str::to_owned).collect(),
        }
    }

    fn split<'a>(&self, line: &'a str) -> Option<Line<'a>> {
        let line = if self.has_time {
            line.split_once(',')?.1
        } else {
            line
        };
        let mut values = line.strip_suffix(',')?.rsplitn(self.names.len() + 1, ',');
        let mut traffic = Traffic::default();
        let mut interface = "";
        for name in self.names.iter().rev() {
            let value = values.next()?;
            match name.as_str() {
                "bytes_in" => traffic.down = parse_bytes(value)?,
                "bytes_out" => traffic.up = parse_bytes(value)?,
                "interface" => interface = value,
                _ => {}
            }
        }
        Some(Line {
            name: values.next()?.trim_start(),
            interface,
            traffic,
        })
    }
}

fn parse_bytes(value: &str) -> Option<u64> {
    // nettop leaves the byte counts of a closed connection blank.
    if value.is_empty() {
        return Some(0);
    }
    value.parse().ok()
}

fn parse_endpoint(endpoint: &str) -> Option<Endpoint> {
    // IPv4 endpoints look like 192.0.2.1:443 and IPv6 ones like 2001:db8::1%en0.443.
    let is_ipv4 = endpoint.matches(':').count() == 1;
    let (address, port) = endpoint.rsplit_once(if is_ipv4 { ':' } else { '.' })?;
    let address = address.split('%').next()?;
    Some(Endpoint {
        address: address.parse().ok()?,
        port: port.parse().ok()?,
    })
}

fn is_tunnel(interface: &str) -> bool {
    ["utun", "ipsec", "ppp"]
        .iter()
        .any(|prefix| interface.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = ",interface,bytes_in,bytes_out,\r\n";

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
    fn reads_every_connection_in_the_connection_fixture() {
        let fixture = include_str!("../tests/fixtures/nettop-connections.csv");
        let samples = samples(fixture);
        let connections = samples.iter().flatten().flat_map(|row| &row.connections);
        assert_eq!(samples.len(), 3);
        assert_eq!(connections.count(), fixture.matches("<->").count());

        let push = &samples[0][0];
        assert_eq!(push.name, "apsd");
        assert_eq!(
            push.connections[0].remote,
            Some(Endpoint {
                address: "198.51.100.2".parse().unwrap(),
                port: 5223
            })
        );
        assert_eq!(push.connections[0].traffic, push.traffic);
    }

    #[test]
    fn splits_the_pid_at_the_last_dot() {
        let samples = samples(&format!("{HEADER}com.example.vpn.548,,10,20,\r\n"));
        let row = &samples[0][0];
        assert_eq!((row.name.as_str(), row.pid), ("com.example.vpn", 548));
        assert_eq!(row.traffic, Traffic { down: 10, up: 20 });
    }

    #[test]
    fn accepts_an_optional_time_column() {
        let samples = samples("time,,bytes_in,bytes_out,\r\n10:00:00.000001,curl.42,5,6,\r\n");
        assert_eq!(samples[0][0].name, "curl");
        assert_eq!(samples[0][0].traffic, Traffic { down: 5, up: 6 });
    }

    #[test]
    fn parses_endpoints() {
        for (text, address, port) in [
            ("192.0.2.1:443", "192.0.2.1", 443),
            ("2001:db8::1.443", "2001:db8::1", 443),
            ("fe80::1%en0.5353", "fe80::1", 5353),
        ] {
            let endpoint = parse_endpoint(text).unwrap();
            assert_eq!(endpoint.address, address.parse::<IpAddr>().unwrap());
            assert_eq!(endpoint.port, port);
        }
        for text in ["*:*", "*.*", "", "192.0.2.1"] {
            assert_eq!(parse_endpoint(text), None, "{text}");
        }
    }

    #[test]
    fn recognises_vpn_interfaces() {
        let samples = samples(&format!(
            "{HEADER}curl.42,,2,0,\r\n   tcp4 192.0.2.1:50000<->192.0.2.2:443,utun4,1,0,\r\n   tcp4 192.0.2.1:50001<->192.0.2.2:443,en0,1,0,\r\n"
        ));
        let uses_vpn: Vec<_> = samples[0][0]
            .connections
            .iter()
            .map(|c| c.uses_vpn)
            .collect();
        assert_eq!(uses_vpn, [true, false]);
    }

    #[test]
    fn ignores_malformed_rows() {
        for line in ["", "curl", "curl.42", "curl.x,,1,2,", "curl.42,,-1,2,"] {
            assert!(
                samples(&format!("{HEADER}{line}\r\n"))[0].is_empty(),
                "{line}"
            );
        }
    }
}
