//! Mine solo from the command line with the light miner (the core of the Android app) and print
//! its status every 30 seconds:
//!
//! ```text
//! cargo run -p ltr-light-miner --example light-mine -- \
//!     --network testnet --address tlt1… --threads 1 --datadir DIR --minutes 10
//! ```
//!
//! Options: `--network main|testnet|regtest`, `--address` (an address of that network: the
//! coinbase pays it), `--threads N` (default 1), `--mode light|fast` (default light),
//! `--datadir DIR` (required), `--minutes N` (stop after N minutes; default: run until killed),
//! `--peer HOST:PORT` (repeatable: these peers only, no seeds). Logs go to stderr (`RUST_LOG`).
//!
//! `--print-work` mines nothing: it syncs the headers as the miner does, prints the work the miner
//! would hash first as one JSON line (the fields named as `getblocktemplate` names them, with the
//! roots, the coinbase extra, the 120-byte header with nonce 0 and the whole block) and exits
//! (`ltr_light_miner::work`). No hashing thread starts and nothing is sent. It takes no
//! `--threads`, `--mode` or `--minutes`.

#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::net::{SocketAddr, ToSocketAddrs};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use ltr_light_miner::{Config, Miner, Mode, Status};
use ltr_primitives::Network;
use ltr_primitives::encode::Encode;
use serde_json::json;
use tracing_subscriber::EnvFilter;

const USAGE: &str = "usage: light-mine --network main|testnet|regtest --address ADDRESS \
    --datadir DIR [--threads N] [--mode light|fast] [--minutes N] [--peer HOST:PORT]...\n       \
    light-mine --print-work --network main|testnet|regtest --address ADDRESS --datadir DIR \
    [--peer HOST:PORT]...";
const EVERY: Duration = Duration::from_secs(30);
/// How long `--print-work` waits for the header chain to catch up.
const PRINT_WORK_WAIT: Duration = Duration::from_secs(600);

struct Args {
    network: Network,
    address: String,
    datadir: PathBuf,
    threads: usize,
    mode: Mode,
    minutes: Option<u64>,
    peers: Vec<SocketAddr>,
    print_work: bool,
}

fn parse() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let (mut network, mut address, mut datadir) = (None, None, None);
    let (mut threads, mut mode, mut minutes, mut peers) = (1, Mode::Light, None, Vec::new());
    let (mut print_work, mut mining_flags) = (false, Vec::new());
    while let Some(flag) = it.next() {
        if matches!(flag.as_str(), "--threads" | "--mode" | "--minutes") {
            mining_flags.push(flag.clone());
        }
        let mut value = || it.next().ok_or(format!("{flag} needs a value"));
        match flag.as_str() {
            "--network" => {
                network = Some(
                    value()?
                        .parse::<Network>()
                        .map_err(|e| format!("--network: {e}"))?,
                );
            }
            "--address" => address = Some(value()?),
            "--datadir" => datadir = Some(PathBuf::from(value()?)),
            "--threads" => {
                threads = value()?
                    .parse()
                    .map_err(|_| "--threads: a number".to_owned())?;
            }
            "--mode" => {
                mode = match value()?.as_str() {
                    "light" => Mode::Light,
                    "fast" => Mode::Fast,
                    other => return Err(format!("--mode: light or fast, not {other}")),
                };
            }
            "--minutes" => {
                minutes = Some(
                    value()?
                        .parse()
                        .map_err(|_| "--minutes: a number".to_owned())?,
                );
            }
            "--peer" => {
                let v = value()?;
                peers.extend(
                    v.to_socket_addrs()
                        .map_err(|e| format!("--peer {v}: {e}"))?
                        .take(1),
                );
            }
            "--print-work" => print_work = true,
            "-h" | "--help" => return Err(String::new()),
            other => return Err(format!("unknown option {other}")),
        }
    }
    if print_work && !mining_flags.is_empty() {
        return Err(format!(
            "--print-work builds the work and exits without mining: it takes no {}",
            mining_flags.join(", ")
        ));
    }
    Ok(Args {
        print_work,
        network: network.ok_or("--network is required")?,
        address: address.ok_or("--address is required")?,
        datadir: datadir.ok_or("--datadir is required")?,
        threads,
        mode,
        minutes,
        peers,
    })
}

fn line(started: Instant, s: &Status) -> String {
    let net = s
        .network_hashrate_hs
        .map_or_else(|| "?".to_owned(), |r| format!("{r:.1}"));
    let launch = s.launch.map_or_else(String::new, |l| {
        format!(
            ", launch period: rewards from block {} ({} blocks left)",
            l.first_paid_height, l.blocks_left
        )
    });
    format!(
        "[{:>5} s] {:?} | height {} | peers {} | {} threads {:.2} H/s | network {net} H/s | found {}{launch}",
        started.elapsed().as_secs(),
        s.state,
        s.height.map_or_else(|| "-".to_owned(), |h| h.to_string()),
        s.peers,
        s.threads,
        s.hashrate_hs,
        s.found.len(),
    )
}

/// `--print-work`: the work as one JSON line on stdout.
fn print_work(config: &Config) -> ExitCode {
    let w = match ltr_light_miner::work(config, PRINT_WORK_WAIT) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let line = json!({
        "network": w.network.name(),
        "address": config.payout_address.trim(),
        "height": w.height,
        "previousblockhash": w.prev_hash.to_string(),
        "version": w.version,
        "bits": format!("{:08x}", w.bits),
        "target": hex::encode(w.target),
        "mintime": w.min_time,
        "curtime": w.time,
        "seed_hash": w.seed_hash.to_string(),
        "next_seed_hash": w.next_seed_hash.map(|h| h.to_string()),
        "coinbasevalue": w.coinbase_value.units(),
        "merkleroot": w.block.header.merkle_root.to_string(),
        "witnessroot": w.block.header.witness_root.to_string(),
        "coinbase_extra": hex::encode(&w.coinbase_extra),
        "nonce": w.block.header.nonce,
        "header": hex::encode(w.block.header.encode()),
        "block": hex::encode(w.block.encode()),
    });
    println!("{line}");
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();
    let args = match parse() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let mut config = Config::new(args.network, args.address, args.datadir);
    config.threads = args.threads;
    config.mode = args.mode;
    if !args.peers.is_empty() {
        config.peers_override = Some(args.peers);
    }
    if args.print_work {
        return print_work(&config);
    }
    let miner = match Miner::start(config) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let started = Instant::now();
    let end = args
        .minutes
        .map(|m| started + Duration::from_secs(m.saturating_mul(60)));
    let mut next = started;
    let mut found = Vec::new();
    while end.is_none_or(|e| Instant::now() < e) {
        let s = miner.status();
        if Instant::now() >= next {
            println!("{}", line(started, &s));
            next += EVERY;
        }
        if s.found != found {
            for f in &s.found {
                println!("  found: height {} {} {:?}", f.height, f.hash, f.state);
            }
            found = s.found;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    miner.stop();
    println!("{}", line(started, &miner.status()));
    ExitCode::SUCCESS
}
