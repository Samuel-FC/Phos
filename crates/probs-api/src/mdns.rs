//! Advertises the API as `_probs._tcp` on the local network (M6-02), so
//! Companion and the web remote can find this Mac without an address.

use mdns_sd::{ServiceDaemon, ServiceInfo};

pub(crate) const SERVICE: &str = "_probs._tcp.local.";

/// The advertisement; dropping it withdraws it.
pub(crate) struct Advert {
    daemon: ServiceDaemon,
    fullname: String,
}

impl Advert {
    /// Starts advertising `port`. Failing is not fatal: the API still works
    /// by address, so this logs and returns `None`.
    pub(crate) fn start(port: u16, token: bool) -> Option<Self> {
        let host = gethostname::gethostname().to_string_lossy().into_owned();
        let short = mac_name(&host);
        // Our own host name, not the Mac's: records that differ from the
        // ones macOS publishes for the Mac could make it rename the Mac.
        let host_name = format!("probs-{}.local.", dns_label(&short));
        let instance = format!("ProBS on {short}");
        let properties = [
            ("version", probs_core::VERSION),
            ("api", "/api/v1"),
            ("token", if token { "required" } else { "none" }),
        ];
        let result = ServiceDaemon::new().and_then(|daemon| {
            let info = ServiceInfo::new(SERVICE, &instance, &host_name, "", port, &properties[..])?
                .enable_addr_auto();
            let fullname = info.get_fullname().to_owned();
            daemon.register(info)?;
            Ok(Self { daemon, fullname })
        });
        match result {
            Ok(advert) => {
                tracing::info!(name = %instance, port, "advertising the API over mDNS");
                Some(advert)
            }
            Err(e) => {
                tracing::warn!(error = %e, "could not advertise the API over mDNS");
                None
            }
        }
    }
}

impl Drop for Advert {
    fn drop(&mut self) {
        let _ = self.daemon.unregister(&self.fullname);
        let _ = self.daemon.shutdown();
    }
}

/// "Samuels-MacBook-Pro.local" → "Samuels-MacBook-Pro".
fn mac_name(host: &str) -> String {
    let name = host.trim_end_matches('.').trim_end_matches(".local");
    if name.is_empty() {
        "Mac".to_owned()
    } else {
        name.to_owned()
    }
}

/// Letters, digits and hyphens only, as a DNS host label allows.
fn dns_label(name: &str) -> String {
    let label: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let label = label.trim_matches('-');
    if label.is_empty() {
        "mac".to_owned()
    } else {
        label.chars().take(50).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_fit_dns() {
        assert_eq!(mac_name("Samuels-MacBook-Pro.local"), "Samuels-MacBook-Pro");
        assert_eq!(mac_name(""), "Mac");
        assert_eq!(dns_label("Kerk Mac mini"), "Kerk-Mac-mini");
        assert_eq!(dns_label("Ünïcode"), "n-code");
    }
}
