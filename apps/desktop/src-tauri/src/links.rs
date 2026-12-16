//! The links the app opens in the person's browser, and how each is made.
//!
//! The screen never passes a URL. It names a [`Link`], and this module makes the address from
//! fixed parts and the few checked values each link takes (a transaction id, an address, the app's
//! version). So nothing a page, a peer or a file says can send the browser anywhere else, and the
//! bug report carries the three facts it names and nothing more.

use std::fmt::Write as _;

use crate::config::Network;
use crate::deeplink::percent_encode;

/// The help page of questions and answers.
pub const FAQ: &str = "https://lataris.com/faq";
/// The place to ask other people.
pub const DISCUSSIONS: &str = "https://github.com/lataris-network/lataris/discussions";
/// The page to open a bug report.
pub const NEW_ISSUE: &str = "https://github.com/lataris-network/lataris/issues/new";
/// The project's releases.
pub const RELEASES: &str = "https://github.com/lataris-network/lataris/releases";
/// Where test coins are given out.
pub const FAUCET: &str = "https://faucet.lataris.com/";
/// The main network's block explorer.
pub const EXPLORER: &str = "https://explorer.lataris.com";
/// The testnet's block explorer (every testnet host carries the `testnet-` prefix; contrib/deploy).
pub const TESTNET_EXPLORER: &str = "https://testnet-explorer.lataris.com";

/// Every address the app may open starts with one of these.
pub const ALLOWED_PREFIXES: [&str; 5] = [
    "https://lataris.com/",
    "https://faucet.lataris.com/",
    "https://explorer.lataris.com/",
    "https://testnet-explorer.lataris.com/",
    "https://github.com/lataris-network/lataris/",
];

/// A link the screen may ask for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
    /// Questions and answers.
    Faq,
    /// Discussions on GitHub.
    Discussions,
    /// The download page (the update notice).
    Download,
    /// A new bug report, filled with the app's version, the system and the network.
    ReportBug,
    /// The faucet, with the wallet's address filled in. Testnet only.
    Faucet {
        /// A receive address of the wallet.
        address: String,
    },
    /// A transaction in the network's explorer (main or the testnet; none on regtest).
    ExplorerTx {
        /// The transaction id (64 hex digits).
        txid: String,
    },
    /// The release file that holds the Windows miner (`lataris-miner-VERSION-x86_64-pc-windows-gnu.zip`
    /// of this app's version), which is not in the installer.
    MinerDownload,
    /// A block in the network's explorer (main or the testnet; none on regtest).
    ExplorerBlock {
        /// The block's hash (64 hex digits).
        hash: String,
    },
    /// An address in the network's explorer, for that network's addresses.
    ExplorerAddress {
        /// An address of this network.
        address: String,
    },
}

/// What a bug report may say about this computer: the app's version, the system and the network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    /// The app's version, `0.1.0`.
    pub version: String,
    /// The system, as `linux x86_64`.
    pub os: String,
    /// The network the app runs, as the app names it (`Testnet`), when it runs one.
    pub network: Option<String>,
}

impl Facts {
    /// The facts of this build and this system.
    pub fn here(network: Option<Network>) -> Self {
        Self {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            os: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
            network: network.map(|n| n.display_name().to_owned()),
        }
    }
}

/// An address of the test network, as far as it can be told without the checksum.
fn testnet_address(a: &str) -> bool {
    address_with(a, "tlt1")
}

fn main_address(a: &str) -> bool {
    address_with(a, "lt1")
}

/// A lower-case address of the network whose prefix is `hrp1`, in letters and digits only.
fn address_with(a: &str, hrp1: &str) -> bool {
    let lower = a.to_ascii_lowercase();
    a == lower
        && a.len() <= 200
        && a.starts_with(hrp1)
        && a.len() >= 12
        && a.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// An explorer's address, and the check that an address belongs to its network.
type Explorer = (&'static str, fn(&str) -> bool);

/// The explorer of `network`, and whether `address` belongs to it: main's at explorer.lataris.com,
/// the testnet's at testnet-explorer.lataris.com; none for regtest.
fn explorer_of(network: Option<Network>) -> Option<Explorer> {
    match network {
        Some(Network::Main) => Some((EXPLORER, main_address)),
        Some(Network::Devnet) => Some((TESTNET_EXPLORER, testnet_address)),
        Some(Network::Regtest) | None => None,
    }
}

fn txid(t: &str) -> bool {
    t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Whether the links that point at test-network services are offered on `network`.
pub const fn testnet_services(network: Network) -> bool {
    matches!(network, Network::Devnet)
}

/// The address to open for `link`, or why there is none.
pub fn url(link: &Link, facts: &Facts, network: Option<Network>) -> Result<String, String> {
    let on_testnet = network.is_some_and(testnet_services);
    match link {
        Link::Faq => Ok(FAQ.to_owned()),
        Link::Discussions => Ok(DISCUSSIONS.to_owned()),
        Link::Download => Ok(crate::update::DOWNLOAD_URL.to_owned()),
        Link::ReportBug => Ok(report_url(facts)),
        Link::MinerDownload => miner_url(&facts.version),
        Link::Faucet { address } => {
            if !on_testnet {
                return Err("the faucet gives out test coins on Testnet only".to_owned());
            }
            if !testnet_address(address) {
                return Err("that is not a Testnet address".to_owned());
            }
            Ok(format!("{FAUCET}?address={}", percent_encode(address)))
        }
        Link::ExplorerTx { txid: t } => {
            let Some((explorer, _)) = explorer_of(network) else {
                return Err("there is no public explorer for this network".to_owned());
            };
            if !txid(t) {
                return Err("that is not a transaction id".to_owned());
            }
            Ok(format!("{explorer}/tx/{}", t.to_ascii_lowercase()))
        }
        Link::ExplorerBlock { hash } => {
            let Some((explorer, _)) = explorer_of(network) else {
                return Err("there is no public explorer for this network".to_owned());
            };
            if !txid(hash) {
                return Err("that is not a block hash".to_owned());
            }
            Ok(format!("{explorer}/block/{}", hash.to_ascii_lowercase()))
        }
        Link::ExplorerAddress { address } => {
            let Some((explorer, of_network)) = explorer_of(network) else {
                return Err("there is no public explorer for this network".to_owned());
            };
            if !of_network(address) {
                return Err("that is not an address of this network".to_owned());
            }
            Ok(format!("{explorer}/address/{}", percent_encode(address)))
        }
    }
}

/// The release's download of the Windows miner, for `version` (the app's own, which is the release's):
/// the file on GitHub's release page of the tag `v<version>`.
pub fn miner_url(version: &str) -> Result<String, String> {
    let ok = !version.is_empty()
        && version
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'.' || b == b'-' || b.is_ascii_lowercase());
    if !ok {
        return Err("this app's version is not one a release has".to_owned());
    }
    Ok(format!(
        "{RELEASES}/download/v{version}/lataris-miner-{version}-x86_64-pc-windows-gnu.zip"
    ))
}

/// The new-issue page with a body that holds the version, the system and the network, and a place
/// for the person's own words.
pub fn report_url(facts: &Facts) -> String {
    let mut body = format!(
        "App version: {}\nSystem: {}\n",
        clean(&facts.version),
        clean(&facts.os)
    );
    if let Some(n) = &facts.network {
        let _ = writeln!(body, "Network: {}", clean(n));
    }
    body.push_str("\nWhat happened:\n");
    format!("{NEW_ISSUE}?body={}", percent_encode(&body))
}

/// A fact reduced to printable ASCII on one line, so nothing else can ride in it.
fn clean(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                c
            } else {
                '?'
            }
        })
        .take(64)
        .collect()
}

/// Whether `url` is one the app may hand to the system: https, one of the fixed sites, and
/// nothing a shell or a URL parser could read as something else.
pub fn allowed(url: &str) -> bool {
    url.len() <= 2_048
        && ALLOWED_PREFIXES.iter().any(|p| url.starts_with(p))
        && url.bytes().all(|b| {
            b.is_ascii_graphic()
                && !matches!(
                    b,
                    b'"' | b'\'' | b'`' | b'\\' | b'<' | b'>' | b'^' | b'|' | b'{' | b'}'
                )
        })
        && !url.contains("..")
        && !url.contains('@')
}

#[cfg(test)]
mod tests {
    use super::*;

    const TXID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const ADDR: &str = "tlt1qpzry9x8gf2tvdw0s3jn54khce6mua7lqpzry9x8gf2tvdw0s3";

    fn facts() -> Facts {
        Facts {
            version: "0.1.0".into(),
            os: "linux x86_64".into(),
            network: Some("Testnet".into()),
        }
    }

    #[test]
    fn the_fixed_links_are_fixed() {
        for (link, want) in [
            (Link::Faq, "https://lataris.com/faq"),
            (
                Link::Discussions,
                "https://github.com/lataris-network/lataris/discussions",
            ),
            (Link::Download, "https://lataris.com/download"),
        ] {
            assert_eq!(url(&link, &facts(), None).unwrap(), want);
            assert!(allowed(want));
        }
    }

    #[test]
    fn the_bug_report_holds_the_version_the_system_and_the_network_only() {
        let u = url(&Link::ReportBug, &facts(), Some(Network::Devnet)).unwrap();
        assert!(u.starts_with("https://github.com/lataris-network/lataris/issues/new?body="));
        assert!(allowed(&u));
        let body = u.split_once("body=").unwrap().1;
        assert_eq!(
            body,
            "App%20version%3A%200.1.0%0ASystem%3A%20linux%20x86_64%0ANetwork%3A%20Testnet%0A%0AWhat%20happened%3A%0A"
        );
        // Without a network the line is left out.
        let f = Facts {
            network: None,
            ..facts()
        };
        assert!(!report_url(&f).contains("Network"));
        // Nothing but printable ASCII rides in a fact.
        let f = Facts {
            version: "0.1.0\nEvil: yes\u{202e}".into(),
            ..facts()
        };
        let u = report_url(&f);
        assert!(!u.contains("Evil%3A%20yes\n") && !u.contains("%E2%80%AE"));
        // Only the three facts and the closing prompt: no path, no user name, no address.
        let words = body_text(&report_url(&facts()));
        assert_eq!(words.lines().filter(|l| l.contains(':')).count(), 4);
    }

    fn body_text(u: &str) -> String {
        let raw = u.split_once("body=").unwrap().1;
        let mut out = Vec::new();
        let b = raw.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%' {
                out.push(u8::from_str_radix(&raw[i + 1..i + 3], 16).unwrap());
                i += 3;
            } else {
                out.push(b[i]);
                i += 1;
            }
        }
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn the_windows_miner_is_the_release_file_of_this_version() {
        let url = url(&Link::MinerDownload, &facts(), None).unwrap();
        assert_eq!(
            url,
            format!(
                "https://github.com/lataris-network/lataris/releases/download/v{0}/lataris-miner-{0}-x86_64-pc-windows-gnu.zip",
                facts().version
            )
        );
        assert!(allowed(&url));
        assert!(miner_url("").is_err());
        assert!(miner_url("0.1.1/../x").is_err());
        assert!(miner_url("0.1.1 ").is_err());
    }

    #[test]
    fn a_block_opens_in_the_networks_explorer_by_its_hash() {
        let hash = "AB".repeat(32);
        let lower = hash.to_ascii_lowercase();
        let link = Link::ExplorerBlock { hash: hash.clone() };
        assert_eq!(
            url(&link, &facts(), Some(Network::Main)).unwrap(),
            format!("https://explorer.lataris.com/block/{lower}")
        );
        assert_eq!(
            url(&link, &facts(), Some(Network::Devnet)).unwrap(),
            format!("https://testnet-explorer.lataris.com/block/{lower}")
        );
        assert!(url(&link, &facts(), Some(Network::Regtest)).is_err());
        assert!(url(&link, &facts(), None).is_err());
        for bad in ["", "ab", "../x", &format!("{}?", &hash[..63])] {
            let link = Link::ExplorerBlock { hash: bad.into() };
            assert!(url(&link, &facts(), Some(Network::Main)).is_err(), "{bad}");
        }
        assert!(allowed(&url(&link, &facts(), Some(Network::Main)).unwrap()));
    }

    #[test]
    fn test_coins_on_the_testnet_only_and_each_network_has_its_own_explorer() {
        let t = Some(Network::Devnet);
        assert_eq!(
            url(
                &Link::Faucet {
                    address: ADDR.into()
                },
                &facts(),
                t
            )
            .unwrap(),
            format!("https://faucet.lataris.com/?address={ADDR}")
        );
        assert_eq!(
            url(&Link::ExplorerTx { txid: TXID.into() }, &facts(), t).unwrap(),
            format!("https://testnet-explorer.lataris.com/tx/{TXID}")
        );
        assert_eq!(
            url(
                &Link::ExplorerAddress {
                    address: ADDR.into()
                },
                &facts(),
                t
            )
            .unwrap(),
            format!("https://testnet-explorer.lataris.com/address/{ADDR}")
        );
        // Main has an explorer of its own, for main's addresses only.
        let m = Some(Network::Main);
        assert_eq!(
            url(&Link::ExplorerTx { txid: TXID.into() }, &facts(), m).unwrap(),
            format!("https://explorer.lataris.com/tx/{TXID}")
        );
        let main_addr = ADDR.replacen("tlt1", "lt1", 1);
        assert_eq!(
            url(
                &Link::ExplorerAddress {
                    address: main_addr.clone()
                },
                &facts(),
                m
            )
            .unwrap(),
            format!("https://explorer.lataris.com/address/{main_addr}")
        );
        assert!(
            url(
                &Link::ExplorerAddress {
                    address: ADDR.into()
                },
                &facts(),
                m
            )
            .is_err()
        );
        // Test coins are given out on the testnet only.
        assert!(url(&Link::Faucet { address: main_addr }, &facts(), m).is_err());
        for other in [Some(Network::Regtest), None] {
            for link in [
                Link::Faucet {
                    address: ADDR.into(),
                },
                Link::ExplorerTx { txid: TXID.into() },
                Link::ExplorerAddress {
                    address: ADDR.into(),
                },
            ] {
                assert!(url(&link, &facts(), other).is_err(), "{link:?} {other:?}");
            }
        }
    }

    #[test]
    fn values_in_a_link_are_checked() {
        let t = Some(Network::Devnet);
        for bad in [
            "",
            "tlt1",
            "lt1qpzry9x8gf2tvdw0s3jn54",
            "tlt1abc?x=1&y=2",
            "tlt1abc/../../x",
            "TLT1QPZRY9X8GF2TVDW0S3",
            "tlt1abc def",
            "tlt1abcdefgh\u{e9}",
        ] {
            assert!(
                url(
                    &Link::Faucet {
                        address: bad.into()
                    },
                    &facts(),
                    t
                )
                .is_err(),
                "{bad:?}"
            );
            assert!(
                url(
                    &Link::ExplorerAddress {
                        address: bad.into()
                    },
                    &facts(),
                    t
                )
                .is_err(),
                "{bad:?}"
            );
        }
        for bad in [
            "",
            "abc",
            &TXID[1..],
            &format!("{TXID}0"),
            &format!("{}g", &TXID[1..]),
            "../../x",
        ] {
            assert!(
                url(&Link::ExplorerTx { txid: bad.into() }, &facts(), t).is_err(),
                "{bad:?}"
            );
        }
        // Capitals in a transaction id are written the way the explorer does.
        let up = TXID.to_ascii_uppercase();
        assert!(
            url(&Link::ExplorerTx { txid: up }, &facts(), t)
                .unwrap()
                .ends_with(TXID)
        );
    }

    #[test]
    fn only_the_fixed_sites_may_be_opened() {
        assert!(allowed("https://lataris.com/download"));
        assert!(allowed("https://explorer.lataris.com/tx/abc"));
        for bad in [
            "http://lataris.com/",
            "https://lataris.com.evil.example/",
            "https://evil.example/https://lataris.com/",
            "https://lataris.com/x y",
            "https://lataris.com/\"; rm -rf ~",
            "https://lataris.com/a|calc",
            "https://lataris.com/a^&calc",
            "https://lataris.com@evil.example/",
            "https://lataris.com/../../etc",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "",
        ] {
            assert!(!allowed(bad), "{bad:?}");
        }
        assert!(!allowed(&format!(
            "https://lataris.com/{}",
            "a".repeat(3_000)
        )));
    }
}
