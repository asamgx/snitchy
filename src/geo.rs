use std::{
    fs,
    net::IpAddr,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use maxminddb::Reader;
use serde::Deserialize;

use crate::identity::visible;

const DATABASES: [&str; 2] = ["country", "asn"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Place {
    pub network: Option<String>,
    pub country: Option<String>,
}

#[derive(Default)]
pub struct Geo {
    countries: Option<Reader<Vec<u8>>>,
    networks: Option<Reader<Vec<u8>>>,
}

#[derive(Deserialize)]
struct CountryRecord {
    country: Option<Country>,
}

#[derive(Deserialize)]
struct Country {
    names: Option<Names>,
}

#[derive(Deserialize)]
struct Names {
    en: Option<String>,
}

#[derive(Deserialize)]
struct NetworkRecord {
    autonomous_system_organization: Option<String>,
}

impl Geo {
    pub fn load() -> Self {
        let open = |name| Reader::open_readfile(database_path(&directory()?, name)).ok();
        Self {
            countries: open("country"),
            networks: open("asn"),
        }
    }

    pub fn is_complete(&self) -> bool {
        self.countries.is_some() && self.networks.is_some()
    }

    pub fn locate(&self, address: IpAddr) -> Place {
        let address = address.to_canonical();
        if is_local(address) {
            return Place {
                network: Some("Local network".to_owned()),
                country: None,
            };
        }
        let country = lookup::<CountryRecord>(self.countries.as_ref(), address)
            .and_then(|record| record.country?.names?.en);
        let network = lookup::<NetworkRecord>(self.networks.as_ref(), address)
            .and_then(|record| record.autonomous_system_organization);
        Place {
            network: network.as_deref().map(visible),
            country: country.as_deref().map(visible),
        }
    }
}

fn lookup<T: for<'de> Deserialize<'de>>(
    reader: Option<&Reader<Vec<u8>>>,
    address: IpAddr,
) -> Option<T> {
    reader?.lookup(address).ok()?.decode().ok()?
}

fn is_local(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => {
            let is_shared = address.octets()[0] == 100 && address.octets()[1] & 0xC0 == 64;
            address.is_private()
                || address.is_loopback()
                || address.is_link_local()
                || address.is_multicast()
                || address.is_broadcast()
                || is_shared
        }
        IpAddr::V6(address) => {
            address.is_loopback()
                || address.is_unique_local()
                || address.is_unicast_link_local()
                || address.is_multicast()
        }
    }
}

pub fn directory() -> Option<PathBuf> {
    let home = std::env::home_dir()?;
    Some(home.join("Library/Application Support/snitchy"))
}

fn database_path(directory: &Path, name: &str) -> PathBuf {
    directory.join(format!("{name}.mmdb"))
}

fn declined_marker() -> Option<PathBuf> {
    Some(directory()?.join("without-places"))
}

pub fn is_offer_declined() -> bool {
    declined_marker().is_some_and(|marker| marker.exists())
}

pub fn decline_offer() -> Result<()> {
    let marker = declined_marker().context("could not find your home folder")?;
    fs::create_dir_all(marker.with_file_name(""))?;
    fs::write(marker, "")?;
    Ok(())
}

pub fn update() -> Result<()> {
    let directory = directory().context("could not find your home folder")?;
    fs::create_dir_all(&directory)
        .with_context(|| format!("could not create {}", directory.display()))?;
    let (year, month) = current_month()?;
    for name in DATABASES {
        println!("Downloading the {name} database...");
        // A new month's file can appear a few days late.
        download(&directory, name, year, month).or_else(|_| {
            let (year, month) = previous_month(year, month);
            download(&directory, name, year, month)
        })?;
    }
    println!("Done. IP data by DB-IP.com, licensed under CC BY 4.0.");
    Ok(())
}

fn download(directory: &Path, name: &str, year: i32, month: i32) -> Result<()> {
    let url = format!("https://download.db-ip.com/free/dbip-{name}-lite-{year}-{month:02}.mmdb.gz");
    let unpacked = directory.join(format!("{name}.download"));
    let packed = directory.join(format!("{name}.download.gz"));
    let result = run(Command::new("/usr/bin/curl")
        .args(["-fsSL", "--proto", "=https", "--connect-timeout", "15"])
        .args(["--max-time", "300", "-o"])
        .arg(&packed)
        .arg(&url))
    .and_then(|()| run(Command::new("/usr/bin/gunzip").arg("-f").arg(&packed)))
    .and_then(|()| {
        let reader = Reader::open_readfile(&unpacked)?;
        ensure!(
            reader.metadata().database_type.starts_with("DBIP-"),
            "{url} is not a DB-IP database"
        );
        fs::rename(&unpacked, database_path(directory, name))?;
        Ok(())
    });
    for leftover in [packed, unpacked] {
        let _ = fs::remove_file(leftover);
    }
    result.with_context(|| format!("could not update the {name} database"))
}

fn run(command: &mut Command) -> Result<()> {
    let output = command.output()?;
    if !output.status.success() {
        bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(())
}

fn current_month() -> Result<(i32, i32)> {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let seconds = libc::time_t::try_from(seconds)?;
    // SAFETY: tm is plain data, so all zeroes is a valid value.
    let mut date: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers refer to live values for the duration of the call.
    let result = unsafe { libc::gmtime_r(&raw const seconds, &raw mut date) };
    ensure!(!result.is_null(), "could not read the current date");
    Ok((date.tm_year + 1900, date.tm_mon + 1))
}

fn previous_month(year: i32, month: i32) -> (i32, i32) {
    if month == 1 {
        (year - 1, 12)
    } else {
        (year, month - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_local_addresses() {
        for address in [
            "10.0.0.1",
            "192.168.1.1",
            "100.64.0.1",
            "100.127.255.255",
            "224.0.0.251",
            "::1",
            "fe80::1",
            "fd00::1",
            "ff02::fb",
            "::ffff:192.168.1.1",
        ] {
            let place = Geo::default().locate(address.parse().unwrap());
            assert_eq!(place.network.as_deref(), Some("Local network"), "{address}");
        }
    }

    #[test]
    fn leaves_public_addresses_unknown_without_a_database() {
        for address in ["203.0.113.1", "100.63.0.1", "100.128.0.1", "2001:db8::1"] {
            let place = Geo::default().locate(address.parse().unwrap());
            assert_eq!(place, Place::default(), "{address}");
        }
    }

    #[test]
    fn steps_back_over_a_new_year() {
        assert_eq!(previous_month(2027, 1), (2026, 12));
        assert_eq!(previous_month(2026, 12), (2026, 11));
    }
}
