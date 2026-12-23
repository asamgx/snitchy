use std::{
    fs,
    net::{Ipv4Addr, Ipv6Addr},
};

fn endpoints(line: &str) -> Option<(&str, [&str; 2])> {
    let (connection, _) = line.split_once(',')?;
    let (protocol, addresses) = connection.trim_start().split_once(' ')?;
    let (local, remote) = addresses.trim_start().split_once("<->")?;
    Some((protocol, [local, remote]))
}

fn is_documentation_address(protocol: &str, endpoint: &str) -> bool {
    let separator = if protocol.ends_with('6') { '.' } else { ':' };
    let (address, _port) = endpoint
        .rsplit_once(separator)
        .expect("endpoint has a port");
    if address == "*" {
        return true;
    }
    if protocol.ends_with('6') {
        let address = address.split('%').next().unwrap_or(address);
        let address: Ipv6Addr = address.parse().expect("valid IPv6 address");
        address.segments()[..2] == [0x2001, 0x0db8]
    } else {
        address
            .parse::<Ipv4Addr>()
            .expect("valid IPv4 address")
            .is_documentation()
    }
}

#[test]
fn fixtures_only_use_documentation_addresses() {
    let mut checked = 0;
    for entry in fs::read_dir("tests/fixtures").expect("fixtures directory") {
        let path = entry.expect("fixture entry").path();
        let contents = fs::read_to_string(&path).expect("readable fixture");
        for (protocol, pair) in contents.lines().filter_map(endpoints) {
            for endpoint in pair {
                assert!(
                    is_documentation_address(protocol, endpoint),
                    "{} contains a real address",
                    path.display()
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 0, "no connections found in fixtures");
}
