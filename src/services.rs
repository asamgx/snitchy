pub struct Service {
    pub name: &'static str,
    pub purpose: &'static str,
}

pub fn find(executable_name: &str) -> Option<Service> {
    let (name, purpose) = match executable_name {
        "apsd" => (
            "Apple push notifications",
            "Keeps a connection open to receive notifications for your apps",
        ),
        "appstoreagent" | "appstored" => (
            "App Store",
            "Checks for, downloads and installs App Store apps",
        ),
        "assistantd" => ("Siri", "Handles Siri requests"),
        "backupd" => ("Time Machine", "Backs up your Mac"),
        "bird" | "cloudd" => ("iCloud", "Syncs data with iCloud for macOS and your apps"),
        "cloudphotod" | "photolibraryd" => ("Photos", "Syncs your photo library"),
        "com.apple.Safari.SafeBrowsing.Service" => (
            "Safari Safe Browsing",
            "Updates Safari's list of dangerous websites",
        ),
        "io.tailscale.ipn.macsys.network-extension" => {
            ("Tailscale", "Carries traffic for the Tailscale VPN")
        }
        "mDNSResponder" => (
            "DNS lookups",
            "Looks up server addresses for all apps and finds devices on your network",
        ),
        "mobileassetd" => (
            "macOS asset downloads",
            "Downloads extra macOS files such as voices, languages and models",
        ),
        "netbiosd" => (
            "Windows file sharing discovery",
            "Finds Windows computers on your network",
        ),
        "nsurlsessiond" => (
            "macOS background downloads",
            "Transfers files in the background for macOS and your apps",
        ),
        "rapportd" => (
            "Nearby Apple devices",
            "Connects to your other Apple devices for features such as Handoff",
        ),
        "sharingd" => (
            "AirDrop and sharing",
            "Handles AirDrop, Handoff and other sharing",
        ),
        "softwareupdated" => (
            "macOS software updates",
            "Checks for and downloads macOS updates",
        ),
        "syspolicyd" => (
            "macOS app security checks",
            "Checks with Apple that apps are safe to open",
        ),
        "timed" => ("Date and time", "Keeps the clock accurate"),
        "trustd" => (
            "Certificate checks",
            "Checks that website and app certificates are still valid",
        ),
        _ => return None,
    };
    Some(Service { name, purpose })
}
